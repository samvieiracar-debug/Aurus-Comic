"""Busca miniaturas somente para edições identificadas no acervo local."""

import argparse
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import sqlite3
from threading import Lock
import time
import unicodedata
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener


RAIZ = Path(__file__).resolve().parent.parent
API = "https://www.comics.org/api/v2/issues/"
MAX_IMAGEM = 2 * 1024 * 1024
JANELA = 3600
CAPITULO = r"cap[ií]tulo\s+#?(\d+)"
VINGADORES = r"os vingadores\s+(\d+)(?:\s+\(\d{4}\))?"
SERIES = {
    "x - men / fabulosos x-men / 1963": ((1576, 2605), CAPITULO),
    "x - men / fabulosos x-men / 2013": ((71939,), CAPITULO),
    "x - men / fabulosos x-men / 2016": ((95480,), CAPITULO),
    "homem-aranha / amazing spider-man": (
        (1570, 11288, 80405, 92892, 126774, 184161), CAPITULO
    ),
    "homem-aranha / o espetacular homem-aranha v2": (
        (11288,), r"(?:o )?espetacular homem-aranha(?:\s+v2)?\s*#?\s*(\d{1,3})(?:\s+.*)?"
    ),
    "homem-aranha / amazing fantasy (2004)": (
        (16206,), r"amazing fantasy\s*#?\s*(\d+)(?:\s+.*)?"
    ),
    "homem-aranha / ultimate spider-man / homem-aranha ultimate vol 01": (
        (7825,), r"ultimate spider-man\s*#?\s*(\d+)(?:\s+.*)?"
    ),
    "homem-aranha / homem aranha & dr. octopus: exposição negativa (2004)": (
        (16139,), r".+?\.0?(\d+)\.de\.05\..+"
    ),
    "homem-aranha / homem-aranha: a vingança do duende verde (2000)": (
        (18333,), r"spider-man revenge of the green goblin\s*\(2000\)\s*-\s*(\d+)"
    ),
    "miles morales / ultimate homem-aranha v2 (2011)": (
        (60934,), rf"(?:{CAPITULO}|ultimate comics homem-aranha\s+v[23]\s+(\d+)(?:\s+.*)?)"
    ),
    "elektra / ultimate (2004)": ((17714,), r"ultimate\.elektra\.(\d+)\.de\.05"),
    "soldado invernal / volume 02": ((135109,), r"soldado invernal\s+#?(\d+)\s+\(2019\).*"),
    "punho de ferro / volume 03": ((6033,), r"punho de ferro\s+v3\s+#?(\d+)\s+\(1998\).*"),
    "deadpool / team-up (vol. 01)": ((40644,), r"#\d+\.\s+capítulo\s+(\d+)"),
    "hulk / planeta hulk (2006) / prólogo": ((11218,), r"\d+\s+-\s+quarteto fantástico\s+vol\.1\s+#(\d+)\b.*"),
    "homem-aranha / arquivos secretos do homem-aranha (1995)": ((5302,), r"arquivos secretos do homem-aranha\s+#(\d+)\s+de\s+25\b.*"),
    "capitão américa / 1968": (
        (1860,), rf"(?:{CAPITULO}|capitão américa\s+v1\s+(\d+)(?:\s+\(\d{{4}}\))?)"
    ),
    "capitão américa / 2018": ((126578,), CAPITULO),
    "vingadores / vingadores (1963)": ((1571, 7252, 7636), rf"(?:{CAPITULO}|{VINGADORES})"),
    "vingadores / fabulosos vingadores / volume 01": ((1571,), VINGADORES),
    "vingadores / 2013": ((70263,), CAPITULO),
    "vingadores / 2018": ((123960,), CAPITULO),
    "marvel premiere": (
        (2055,), rf"(?:{CAPITULO}|marvel premiere\s+(\d+)(?:\s+-\s+.+)?)"
    ),
}
REGRAS = json.loads((RAIZ / "scripts" / "Series-Capas.json").read_text(encoding="utf-8"))
FORMATOS = r"(?:\.(?:pdf|cbr|cbz|cbt|zip|rar|pdt))+$"


class SemRedirecionamento(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def pedir(url, accept, limite, token=None):
    headers = {"Accept": accept, "User-Agent": "EstanteHQ/0.1 (personal comics catalog)"}
    if token:
        headers["Authorization"] = f"Token {token}"
    with build_opener(SemRedirecionamento()).open(Request(url, headers=headers), timeout=15) as res:
        dados = res.read(limite + 1)
        if len(dados) > limite:
            raise ValueError("Resposta maior do que o limite.")
        return res.headers.get_content_type(), dados


def token_gcd():
    token = os.environ.get("ESTANTEHQ_GCD_TOKEN", "").strip()
    if not token and (arquivo := os.environ.get("ESTANTEHQ_GCD_TOKEN_FILE")):
        token = Path(arquivo).read_text(encoding="utf-8-sig").strip()
    return token


def chave(nome):
    unicode = unicodedata.normalize("NFKD", nome.casefold().removeprefix("the "))
    return "".join(c for c in unicode if c.isascii() and c.isalnum())


def nomes_da_pasta(partes):
    """Identifica a série e o ano da coleção mesmo quando estão em pastas diferentes."""
    if not partes or any(re.match(r"(anuais?|anual |especiais|tie-ins?)", p) for p in partes):
        return (), None
    nome = partes[-1]
    ano = None
    if re.fullmatch(r"(19|20)\d\d", nome) and len(partes) > 1:
        ano, nome = int(nome), partes[-2]
    elif inicio := re.fullmatch(r"(.*?)\s*\(((?:19|20)\d\d)\)", nome):
        nome, ano = inicio[1], int(inicio[2])
    if re.search(r"(?:^|\s)v(?:ol(?:ume)?\.?\s*)?\d+\b", nome):
        return (), ano
    return (nome, REGRAS["titulos"].get(nome, nome)), ano


def indice_series(gcd):
    indice = defaultdict(list)
    for id, nome, ano, idioma in gcd.execute("""
        SELECT id,name,year_began,language FROM series
        WHERE issue_count>0 AND (language='pt' OR (language='en' AND publisher='Marvel'))
    """):
        indice[chave(nome)].append((id, ano, idioma))
    return indice


def series_da_pasta(partes, indice):
    escopo = " / ".join(partes)
    if escopo in SERIES:
        return SERIES[escopo]
    if escopo in REGRAS["colecoes"]:
        return tuple(REGRAS["colecoes"][escopo]), None
    nomes, ano = nomes_da_pasta(partes)
    if not nomes:
        return (), None
    # Um título brasileiro exato tem prioridade quando a edição pode ser distinguida.
    brasil = tuple(id for id, inicio, idioma in indice[chave(nomes[0])]
                   if idioma == "pt" and (ano is None or inicio == ano))
    if brasil and ano is not None:
        return (brasil if len(brasil) == 1 else ()), None
    candidatos = {id for nome in nomes for id, inicio, _ in indice[chave(nome)]
                  if ano is None or inicio == ano}
    return (tuple(candidatos) if len(candidatos) == 1 else ()), None


def numerar(nome, partes, regra, complemento):
    nome = re.sub(FORMATOS, "", nome.strip().casefold())
    nome = " ".join(nome.split())
    if regra is not None:
        achado = re.fullmatch(regra, nome)
        if achado:
            return int(next(grupo for grupo in achado.groups() if grupo is not None))
    if achado := re.fullmatch(CAPITULO + r"(?:\s+\(\d{3,4}\)|\s+\[lgy#\d+\])?", nome):
        return int(achado[1])
    if re.fullmatch(r"\d{1,3}", nome):
        return int(nome)
    if complemento and (achado := re.fullmatch(r"black\.panther\.v4\.(\d+)", nome)):
        return int(achado[1])
    # Sem "Capítulo", exige título equivalente pontuado com número, ano opcional e subtítulo.
    candidatos, _ = nomes_da_pasta(partes)
    titulos = {chave(n) for n in candidatos}
    if len(partes) > 1 and re.fullmatch(r"(19|20)\d\d", partes[-1]):
        titulos.add(chave(partes[-2]))
    achado = re.fullmatch(r"(.+?)\s+(\d{1,3})(?:\s+\(\d{4}\))?(?:\s+-\s+.+)?", nome)
    if achado and chave(achado[1]) in titulos:
        return int(achado[2])
    return None


def selecionar(banco, gcd):
    """Os vínculos existentes têm precedência. As exceções exigem série e número inequívocos."""
    banco.execute("PRAGMA foreign_keys=ON")
    arquivos = banco.execute("""
        SELECT f.id,f.folder,f.filename FROM drive_files f
        WHERE f.available=1 AND f.issue_id IS NULL
        AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
        AND NOT EXISTS (SELECT 1 FROM gcd_cover_matches m WHERE m.file_id=f.id)
    """).fetchall()
    indice = indice_series(gcd)
    pastas, numeros = {}, {}
    vinculos = []
    for id, pasta, nome in arquivos:
        if pasta not in pastas:
            partes = tuple(" ".join(p.split()) for p in pasta.casefold().split(" / ")[1:])
            ids, regra = series_da_pasta(partes, indice)
            pastas[pasta] = partes, ids, regra
        partes, ids, regra = pastas[pasta]
        if not ids:
            continue
        numero = numerar(nome, partes, regra, ids == (12471,))
        if numero is None:
            continue
        continuacao = partes == ("vingadores", "vingadores (1963)")
        for serie in ids:
            chave_indice = serie, continuacao
            if chave_indice not in numeros:
                edicoes = defaultdict(list)
                for issue, n in gcd.execute("SELECT id,number FROM issue WHERE series_id=?", (serie,)):
                    if n and (impresso := re.fullmatch(r"(\d+)(?:\s*\((\d+)\))?", n)):
                        numero_publicado = int(impresso[1])
                        if continuacao and serie == 7252:
                            numero_publicado += 402
                        elif continuacao and serie == 7636 and numero_publicado <= 84:
                            numero_publicado = int(impresso[2]) if impresso[2] else 415 + numero_publicado
                        edicoes[numero_publicado].append(issue)
                numeros[chave_indice] = edicoes
        candidatos = [issue for serie in ids for issue in numeros[(serie, continuacao)][numero]]
        if len(candidatos) == 1:
            vinculos.append((id, candidatos[0]))
    with banco:
        banco.executemany("""
            INSERT INTO gcd_cover_matches VALUES (?,?)
            ON CONFLICT(file_id) DO NOTHING
        """, vinculos)
    return banco.execute("""
        SELECT COALESCE(i.gcd_id,cm.gcd_id),COUNT(*)
        FROM drive_files f
        LEFT JOIN issues i ON i.id=f.issue_id
        LEFT JOIN gcd_cover_matches cm ON cm.file_id=f.id
           AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
        WHERE f.available=1 AND COALESCE(i.gcd_id,cm.gcd_id) IS NOT NULL
        GROUP BY 1
    """).fetchall()


def miniatura(url):
    u = urlsplit(url)
    return (
        u.scheme == "https" and u.netloc == "files1.comics.org"
        and u.path.startswith("/img/gcd/covers_by_id/") and not u.fragment
    )


def tipo_imagem(mime, dados):
    return ((mime == "image/jpeg" and dados.startswith(b"\xff\xd8\xff"))
            or (mime == "image/png" and dados.startswith(b"\x89PNG\r\n\x1a\n"))
            or (mime == "image/webp" and dados.startswith(b"RIFF") and dados[8:12] == b"WEBP"))


def espera(erro, padrao):
    try:
        return max(1, int(erro.headers.get("Retry-After")))
    except (TypeError, ValueError):
        return padrao


def reservar_consulta(banco, autenticada, prazo):
    janela = 86400 if autenticada else JANELA
    limite = 1800 if autenticada else 24
    while time.monotonic() < prazo:
        agora = int(time.time())
        with banco:
            banco.execute("DELETE FROM gcd_cover_requests WHERE requested_at <= ?", (agora - 86400,))
            quantidade, primeira = banco.execute("""
                SELECT count(*),min(requested_at) FROM gcd_cover_requests
                WHERE authenticated=? AND requested_at>?
            """, (autenticada, agora - janela)).fetchone()
            if quantidade < limite:
                banco.execute("INSERT INTO gcd_cover_requests VALUES (?,?)", (agora, autenticada))
                return True
        atraso = primeira + janela - agora
        if time.monotonic() + atraso >= prazo:
            break
        print(f"Janela da API completa. Próxima consulta em {atraso} s.")
        time.sleep(atraso)
    return False


class Download:
    def __init__(self, prazo):
        self.prazo = prazo
        self.trava = Lock()
        self.proxima = 0.0

    def imagem(self, registro):
        id, url = registro
        if not url:
            return id, None, None
        if not miniatura(url):
            return None
        with self.trava:
            agora = time.monotonic()
            inicio = max(agora, self.proxima)
            if inicio >= self.prazo:
                return None
            self.proxima = inicio + 0.35
        time.sleep(max(inicio - time.monotonic(), 0))
        try:
            mime, dados = pedir(url, "image/jpeg,image/png,image/webp", MAX_IMAGEM)
            return (id, mime, dados) if tipo_imagem(mime, dados) else None
        except HTTPError as erro:
            if erro.code == 429:
                with self.trava:
                    self.proxima = max(self.proxima, time.monotonic() + espera(erro, 60))
            return None
        except (OSError, ValueError):
            return None


def executar(banco, gcd, minutos, somente_vinculos):
    confirmados = dict(selecionar(banco, gcd))
    alvo = dict(banco.execute("""
        SELECT coalesce(i.gcd_id,m.gcd_id),count(*) FROM drive_files f
        LEFT JOIN issues i ON i.id=f.issue_id
        LEFT JOIN gcd_cover_matches m ON m.file_id=f.id
           AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
        LEFT JOIN file_covers a ON a.file_id=f.id AND a.version=f.version
        WHERE f.available=1 AND a.file_id IS NULL AND i.cover_url IS NULL
        AND coalesce(i.gcd_id,m.gcd_id) IS NOT NULL
        GROUP BY 1
    """).fetchall())
    registrados = {
        id for (id,) in banco.execute("""
            SELECT gcd_id FROM gcd_covers WHERE mime IS NOT NULL OR checked_at > unixepoch()-1209600
        """)
    }
    pendentes = set(alvo) - registrados
    total = banco.execute("SELECT count(*) FROM drive_files WHERE available=1").fetchone()[0]
    com_id = sum(confirmados.values())
    print(f"{total} arquivos verificados, {com_id} com ID no GCD, {total-com_id} sem ID confirmado.")
    print(f"{len(pendentes)} edições com ID ainda precisam da consulta de capa.")
    if somente_vinculos:
        return
    token = token_gcd()
    prazo = time.monotonic() + minutos * 60
    grupos = defaultdict(set)
    for id in pendentes:
        registro = gcd.execute("SELECT series_id FROM issue WHERE id=?", (id,)).fetchone()
        grupos[registro[0] if registro else -id].add(id)
    download = Download(prazo)
    with ThreadPoolExecutor(max_workers=3) as pool:
        def prioridade(grupo):
            serie, ids = grupo
            return (serie != 172165, -sum(alvo[id] for id in ids), serie)

        for serie, ids in sorted(grupos.items(), key=prioridade):
            if time.monotonic() >= prazo:
                break
            url = f"{API}{-serie}/" if serie < 0 else f"{API}?{urlencode({'series':serie,'variant_of':'false','page_size':200})}"
            concluidas = Counter()
            vistos = set()
            while url and ids and url not in vistos:
                if not reservar_consulta(banco, bool(token), prazo):
                    return
                try:
                    _, conteudo = pedir(url, "application/json", 6 * 1024 * 1024, token)
                    pagina = json.loads(conteudo)
                except HTTPError as erro:
                    if erro.code != 429:
                        print(f"GCD série {serie}: HTTP {erro.code}.")
                        break
                    atraso = espera(erro, JANELA)
                    if time.monotonic() + atraso >= prazo:
                        return
                    print(f"GCD pediu uma pausa de {atraso} s.")
                    time.sleep(atraso)
                    continue
                except (OSError, ValueError) as erro:
                    print(f"GCD série {serie}: {type(erro).__name__}.")
                    break
                vistos.add(url)
                itens = [pagina] if serie < 0 else pagina.get("results", [])
                correspondencias = [(i["id"], i.get("cover_url")) for i in itens if i.get("id") in ids]
                ids.difference_update(id for id, _ in correspondencias)
                for gravada in pool.map(download.imagem, correspondencias):
                    if gravada is None:
                        concluidas["indisponíveis"] += 1
                        continue
                    with banco:
                        banco.execute("""
                            INSERT INTO gcd_covers(gcd_id,mime,content) VALUES (?,?,?)
                            ON CONFLICT(gcd_id) DO UPDATE SET
                                mime=excluded.mime,content=excluded.content,checked_at=unixepoch()
                        """, gravada)
                    concluidas["capas" if gravada[1] else "sem imagem no GCD"] += 1
                url = None
                if serie > 0 and (proxima := pagina.get("next")):
                    u = urlsplit(proxima)
                    if (u.scheme == "https" and u.netloc == "www.comics.org"
                            and u.path == "/api/v2/issues/" and parse_qs(u.query).get("series") == [str(serie)]):
                        url = proxima
            if concluidas:
                print(f"Série {serie}: {dict(concluidas)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--minutos", type=int, default=220, choices=range(1, 481), metavar="1–480")
    parser.add_argument("--somente-vinculos", action="store_true")
    args = parser.parse_args()
    pasta = Path(os.environ.get("ESTANTEHQ_DADOS", RAIZ / "dados")).resolve()
    dados = pasta / "estante.sqlite3"
    extrato = pasta / "metadados" / "gcd.sqlite"
    if not dados.is_file() or not extrato.is_file():
        parser.error("O banco da estante e a extração local do GCD precisam estar instalados.")
    with sqlite3.connect(dados, timeout=10) as banco, sqlite3.connect(extrato.as_uri() + "?mode=ro", uri=True) as gcd:
        banco.executescript((RAIZ / "src/capas.sql").read_text(encoding="utf-8"))
        try:
            executar(banco, gcd, args.minutos, args.somente_vinculos)
        finally:
            disponiveis = banco.execute("""
                SELECT count(*) FROM drive_files f
                LEFT JOIN issues i ON i.id=f.issue_id
                LEFT JOIN gcd_cover_matches m ON m.file_id=f.id
                   AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
                LEFT JOIN gcd_covers g ON g.gcd_id=coalesce(i.gcd_id,m.gcd_id)
                LEFT JOIN file_covers a ON a.file_id=f.id AND a.version=f.version
                WHERE f.available=1 AND (g.mime IS NOT NULL OR a.file_id IS NOT NULL OR i.cover_url IS NOT NULL)
            """).fetchone()[0]
            print(f"Capas reais disponíveis na estante: {disponiveis}.")


if __name__ == "__main__":
    main()
