"""Prepara um lote de vínculos para revisão. Abre o SQLite somente para leitura."""

import argparse
from collections import Counter, defaultdict
from contextlib import closing
import json
import os
from pathlib import Path
import re
import sqlite3
import sys
import tempfile
import time
import unicodedata
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener


RAIZ = Path(__file__).resolve().parent.parent
BASE_GCD = "https://www.comics.org/api/v2"
CAPITULO = re.compile(r"(?:capitulo|edicao|issue|chapter)\s*#?\s*([0-9]+)(?:\.(?:pdf|cbr|cbz))?")


class SemRedirecionamento(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


HTTP = build_opener(SemRedirecionamento())


def gravar_json(caminho, dados):
    caminho.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(
        dir=caminho.parent, delete=False, encoding="utf-8", mode="w"
    ) as temporario:
        temporario.write(json.dumps(dados, ensure_ascii=False, indent=2) + "\n")
        provisoria = Path(temporario.name)
    try:
        provisoria.replace(caminho)
    finally:
        provisoria.unlink(missing_ok=True)


def consultar(url):
    partes = urlsplit(url)
    if partes.scheme != "https" or partes.netloc != "www.comics.org" or not (
        partes.path.startswith("/api/v2/series/") or partes.path == "/api/v2/issues/"
    ):
        raise ValueError("A paginação retornou um endereço fora da API oficial do GCD.")
    cabecalhos = {
        "Accept": "application/json",
        "User-Agent": "EstanteHQ/0.1 (catalogue batch preview)",
    }
    token = os.environ.get("ESTANTEHQ_GCD_TOKEN", "").strip()
    if token:
        cabecalhos["Authorization"] = "Token " + token
    with HTTP.open(Request(url, headers=cabecalhos), timeout=20) as resposta:
        return json.load(resposta)


def prazo_gcd(erro):
    espera = erro.headers.get("Retry-After", "")
    segundos = int(espera) if espera.isdecimal() else 3600
    return int(time.time()) + max(1, segundos)

def obter_indice(series_id, cache, atualizar):
    arquivo = cache / f"gcd-serie-{series_id}.json"
    if arquivo.is_file() and not atualizar:
        return json.loads(arquivo.read_text(encoding="utf-8"))

    serie = consultar(f"{BASE_GCD}/series/{series_id}/")
    filtros = urlencode({"series": series_id, "variant_of": "false", "page_size": 100})
    url = f"{BASE_GCD}/issues/?{filtros}"
    vistos, edicoes = set(), []
    while url:
        if url in vistos:
            raise ValueError("O GCD repetiu uma página de resultados.")
        vistos.add(url)
        pagina = consultar(url)
        for edicao in pagina["results"]:
            if edicao["series"]["id"] != series_id:
                raise ValueError("O GCD retornou uma edição de outra série.")
            if edicao.get("variant_of") is None:
                edicoes.append({
                    "id": edicao["id"],
                    "numero_original": edicao["number"],
                    "titulo": edicao.get("title") or "",
                    "data_catalogo": edicao.get("key_date"),
                })
        url = pagina["next"]

    dados = {
        "serie": {
            "id": serie["id"],
            "name": serie["name"],
            "year_began": serie["year_began"],
            "country": serie["country"],
            "publication_type": serie["publication_type"],
        },
        "edicoes": edicoes,
    }
    gravar_json(arquivo, dados)
    return dados


def validar_serie(regra, serie):
    esperado = (
        regra["gcd_series_id"], regra["series"], regra["year"],
        regra["country"], regra["publication_type"],
    )
    encontrado = (
        serie["id"], serie["name"], serie["year_began"],
        serie["country"], serie["publication_type"],
    )
    if esperado != encontrado:
        raise ValueError(f"A identidade do GCD diverge da regra da pasta {regra['folder']}.")


def numero_arquivo(nome):
    normal = unicodedata.normalize("NFD", nome.strip().casefold())
    normal = "".join(letra for letra in normal if not unicodedata.combining(letra))
    achado = CAPITULO.fullmatch(normal)
    return int(achado[1]) if achado else None


def numero_edicao(valor):
    texto = str(valor or "").strip()
    return int(texto) if re.fullmatch(r"[0-9]+", texto) else None


def arquivos_da_pasta(db, pasta):
    consulta = """
        SELECT id, drive_id, filename, format, version, issue_id
        FROM drive_files WHERE available = 1 AND trim(folder) = ?
        ORDER BY filename, id
    """
    return list(db.execute(consulta, (pasta,)))


def avaliar(regra, arquivos, edicoes):
    numeros = {arquivo["id"]: numero_arquivo(arquivo["filename"]) for arquivo in arquivos
               if arquivo["format"] in ("pdf", "cbz", "cbr")}
    repetidos = Counter(n for n in numeros.values() if n is not None)
    indice = defaultdict(list)
    for edicao in edicoes:
        numero = numero_edicao(edicao["numero_original"])
        if numero is not None:
            indice[numero].append(edicao)

    propostas, pendencias, ja_vinculados = [], [], []
    for arquivo in arquivos:
        base = {
            "arquivo_id": arquivo["id"],
            "drive_id": arquivo["drive_id"],
            "nome_arquivo": arquivo["filename"],
            "versao": arquivo["version"],
        }
        numero = numeros.get(arquivo["id"])
        if arquivo["issue_id"] is not None:
            ja_vinculados.append({**base, "issue_id": arquivo["issue_id"]})
        elif arquivo["format"] not in ("pdf", "cbz", "cbr"):
            pendencias.append({**base, "motivo": "formato fora do lote"})
        elif numero is None:
            pendencias.append({**base, "motivo": "nome sem número simples de edição"})
        elif not regra["min_number"] <= numero <= regra["max_number"]:
            pendencias.append({**base, "numero": numero, "motivo": "fora da faixa confirmada"})
        elif repetidos[numero] != 1:
            pendencias.append({**base, "numero": numero, "motivo": "número duplicado na pasta"})
        elif len(indice[numero]) != 1:
            motivo = "número ausente no GCD" if not indice[numero] else "mais de uma edição no GCD"
            pendencias.append({**base, "numero": numero, "motivo": motivo})
        else:
            edicao = indice[numero][0]
            nome = edicao["titulo"] or f"{regra['series']} #{edicao['numero_original']}"
            propostas.append({
                **base,
                "numero": numero,
                "gcd_issue_id": edicao["id"],
                "titulo_catalogo": nome,
                "data_catalogo": edicao["data_catalogo"],
                "fonte": f"https://www.comics.org/issue/{edicao['id']}/",
            })
    return {
        "pasta": regra["folder"],
        "gcd_series_id": regra["gcd_series_id"],
        "serie_catalogo": regra["series"],
        "evidencia": regra["evidence"],
        "propostas": propostas,
        "pendencias": pendencias,
        "ja_vinculados": ja_vinculados,
    }


def gerar(args):
    regras = json.loads(args.regras.read_text(encoding="utf-8-sig"))
    if regras["version"] != 1:
        raise ValueError("Versão do arquivo de regras não reconhecida.")
    pastas = [regra["folder"] for regra in regras["rules"]]
    if len(set(pastas)) != len(pastas):
        raise ValueError("Há mais de uma regra para a mesma pasta.")

    saida = args.saida or args.regras.with_name(args.regras.stem + "-previa.json")
    if saida.resolve() in (args.regras.resolve(), args.banco.resolve()):
        raise ValueError("Escolha um caminho de saída diferente do banco e das regras.")
    cache = args.regras.parent / "cache-gcd"

    lotes, aguardando = [], []
    limite_do_gcd = False
    retomar_em = None
    uri = args.banco.resolve().as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        db.row_factory = sqlite3.Row
        for regra in regras["rules"]:
            if not 0 <= regra["min_number"] <= regra["max_number"]:
                raise ValueError("A faixa numérica da regra é inválida.")
            arquivos = arquivos_da_pasta(db, regra["folder"])
            if not arquivos:
                raise ValueError(f"Pasta ausente no índice: {regra['folder']}")
            series_id = regra["gcd_series_id"]
            arquivo_cache = cache / f"gcd-serie-{series_id}.json"
            so_cache = args.somente_cache or limite_do_gcd
            if so_cache and not arquivo_cache.is_file():
                aguardando.append({"pasta": regra["folder"], "gcd_series_id": series_id})
                continue
            try:
                dados = obter_indice(series_id, cache, args.atualizar_gcd and not so_cache)
            except HTTPError as erro:
                if erro.code != 429:
                    raise
                limite_do_gcd = True
                retomar_em = prazo_gcd(erro)
                if not arquivo_cache.is_file():
                    aguardando.append({"pasta": regra["folder"], "gcd_series_id": series_id})
                    continue
                dados = obter_indice(series_id, cache, False)
            validar_serie(regra, dados["serie"])
            lotes.append(avaliar(regra, arquivos, dados["edicoes"]))

    totais = {chave: sum(len(lote[chave]) for lote in lotes)
              for chave in ("propostas", "pendencias", "ja_vinculados")}
    manifesto = {
        "version": 1,
        "modo": "previa",
        "totais": totais,
        "lotes": lotes,
        "pastas_aguardando_gcd": aguardando,
        "limite_do_gcd": limite_do_gcd,
        "retomar_em": retomar_em,
    }
    gravar_json(saida, manifesto)
    print(f"{len(lotes)} pastas, {totais['propostas']} propostas, "
          f"{totais['pendencias']} pendencias, {totais['ja_vinculados']} ja vinculados.")
    if aguardando:
        print(f"{len(aguardando)} pasta(s) aguardando consulta ao GCD.")
    print(saida.resolve())
    return manifesto



def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--regras", type=Path, required=True)
    cli.add_argument("--banco", type=Path, default=RAIZ / "dados" / "estante.sqlite3")
    cli.add_argument("--saida", type=Path)
    cli.add_argument("--atualizar-gcd", action="store_true", help="Consulta novamente o GCD.")
    cli.add_argument("--somente-cache", action="store_true", help="Gera o lote sem chamadas ao GCD.")
    args = cli.parse_args()
    if args.somente_cache and args.atualizar_gcd:
        cli.error("escolha --somente-cache ou --atualizar-gcd")
    try:
        gerar(args)
    except HTTPError as erro:
        if erro.code == 429:
            print("O GCD limitou as consultas. O cache ja coletado pode ser reutilizado depois.",
                  file=sys.stderr)
        else:
            print(f"O GCD respondeu HTTP {erro.code}.", file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, sqlite3.Error, URLError) as erro:
        print(f"Falha ao preparar a previa: {erro}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
