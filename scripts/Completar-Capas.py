"""Preenche as capas ausentes com a primeira arte de capa do próprio exemplar."""

import argparse
from collections import Counter
from concurrent.futures import ProcessPoolExecutor, as_completed
from multiprocessing import get_context
import os
from pathlib import Path
import sqlite3
import sys
import time


RAIZ = Path(__file__).resolve().parent.parent
DADOS = Path(os.environ.get("ESTANTEHQ_DADOS", RAIZ / "dados")).resolve()
sys.path.insert(0, str(DADOS / "capas-runtime"))

_drive = None
_temporarios = None
_sete_zip = None


def iniciar(portao, frequencia, somente_web):
    global _drive, _temporarios, _sete_zip
    import rarfile
    from capa_arquivo_drive import Drive
    _temporarios = DADOS / "metadados" / "capas-temp"
    rarfile.HACK_TMP_DIR = str(_temporarios)
    _drive = Drive(DADOS, portao, frequencia)
    _drive.somente_web = somente_web
    _sete_zip = os.environ.get("ESTANTEHQ_7ZIP")


def tarefa(referencia, ultima_tentativa, metadado, apenas_miniatura):
    from capa_arquivo_drive import FalhaCapa, preparar
    inicio = time.monotonic()
    try:
        if apenas_miniatura:
            id = referencia[1]
            recursos = {}
            item = _drive.recursos(id, metadado, recursos) if metadado is not None else _drive.metadados(id, recursos)
            if alvo := item.get("shortcutDetails"):
                id = alvo.get("targetId", "")
                if chave := alvo.get("targetResourceKey"):
                    recursos[id] = chave
                item = _drive.metadados(id, recursos)
            if item.get("trashed") or (item.get("capabilities") or {}).get("canDownload") is False:
                raise FalhaCapa("miniatura_indisponivel")
            dados = _drive.miniatura(item.get("thumbnailLink"))
            if not dados:
                raise FalhaCapa("miniatura_indisponivel")
            pagina = 1
        else:
            dados, pagina = preparar(_drive, referencia, _temporarios, ultima_tentativa, metadado, _sete_zip)
        return referencia, dados, pagina, None, 0, time.monotonic() - inicio
    except FalhaCapa as erro:
        return referencia, None, None, erro.motivo, erro.espera, time.monotonic() - inicio
    except Exception as erro:
        # A exceção original pode conter um URL temporário do Drive.
        transitorio = erro.__class__.__module__.startswith(("requests", "urllib3"))
        return referencia, None, None, type(erro).__name__, 45 if transitorio else 0, time.monotonic() - inicio


ASSOCIACOES = """
FROM drive_files f
LEFT JOIN issues i ON i.id=f.issue_id
LEFT JOIN gcd_cover_matches m ON m.file_id=f.id
  AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
LEFT JOIN gcd_covers g ON g.gcd_id=coalesce(i.gcd_id,m.gcd_id)
LEFT JOIN file_covers a ON a.file_id=f.id AND a.version=f.version
LEFT JOIN file_cover_failures e ON e.file_id=f.id AND e.version=f.version
WHERE f.available=1
"""
FALTANTE = " AND g.mime IS NULL AND a.file_id IS NULL AND i.cover_url IS NULL"


def mostrar(banco, final=False):
    total, capas, extraidas = banco.execute("""
        SELECT count(*), coalesce(sum(g.mime IS NOT NULL OR a.file_id IS NOT NULL OR i.cover_url IS NOT NULL),0),
        coalesce(sum(a.file_id IS NOT NULL),0)
    """ + ASSOCIACOES).fetchone()
    print(f"{'Balanço' if final else 'Estante'}: {capas}/{total} capas, {extraidas} extraídas dos arquivos.", flush=True)
    if final and capas != total:
        causas = banco.execute("SELECT coalesce(e.reason,'na_fila'),count(*) " + ASSOCIACOES
                               + FALTANTE + " GROUP BY 1 ORDER BY 2 DESC").fetchall()
        print("Pendências:", dict(causas), flush=True)
    return total - capas


def salvar(banco, resultado):
    referencia, dados, pagina, causa, espera, duracao = resultado
    id, _, versao, _ = referencia
    if causa in ("prazo_encerrado", "miniatura_indisponivel"):
        return False, causa, duracao
    with banco:
        if dados:
            banco.execute("""
                INSERT INTO file_covers(file_id,version,content,page)
                SELECT id,version,?,? FROM drive_files WHERE id=? AND available=1 AND version=?
                ON CONFLICT(file_id) DO UPDATE SET version=excluded.version,content=excluded.content,page=excluded.page
            """, (dados, pagina, id, versao))
            banco.execute("DELETE FROM file_cover_failures WHERE file_id=? AND version=?", (id, versao))
        else:
            banco.execute("""
                INSERT INTO file_cover_failures VALUES (?,?,1,?,unixepoch()+?)
                ON CONFLICT(file_id) DO UPDATE SET
                   attempts=CASE WHEN version=excluded.version THEN attempts+1 ELSE 1 END,
                   version=excluded.version,reason=excluded.reason,retry_at=excluded.retry_at
            """, (id, versao, causa, max(30, espera) if espera else 86400))
    return bool(dados), causa, duracao


def fila(banco, tamanho, amostra, cursor=None, limite_id=None):
    filtros = FALTANTE + " AND (e.retry_at IS NULL OR e.retry_at<=unixepoch())"
    if limite_id is not None:
        filtros += f" AND f.id<={int(limite_id)}"
    campos = "SELECT f.id,f.drive_id,f.version,f.format "
    if cursor is not None:
        return banco.execute(campos + ASSOCIACOES + FALTANTE + " AND f.id>? ORDER BY f.id LIMIT ?", (cursor, tamanho)).fetchall()
    if amostra:
        por_formato = campos.rstrip() + ",row_number() OVER (PARTITION BY f.format ORDER BY f.id) AS ordem "
        por_formato += ASSOCIACOES + filtros
        return banco.execute(f"SELECT id,drive_id,version,format FROM ({por_formato}) WHERE ordem<=?",
                             (tamanho,)).fetchall()
    return banco.execute(campos + ASSOCIACOES + filtros + """
        ORDER BY coalesce(e.attempts,0),
                 CASE WHEN coalesce(i.gcd_id,m.gcd_id) IS NULL THEN 0 ELSE 1 END,
                 CASE f.format WHEN 'pdf' THEN 0 ELSE 1 END,f.id LIMIT ?
    """, (tamanho,)).fetchall()


def executar(banco, minutos, processos, frequencia, amostra, aceitar_primeira, aguardar, miniaturas, limite_id, somente_web):
    from capa_arquivo_drive import Drive, FalhaCapa
    prazo = time.monotonic() + minutos * 60
    ctx = get_context("spawn")
    portao = ctx.Array("d", [0, time.monotonic() + aguardar, prazo, 0])
    drive = Drive(DADOS, portao, frequencia)
    lote_api = True
    completadas, erros = 0, Counter()
    cursor = 0 if miniaturas else None
    mostrar(banco)
    with ProcessPoolExecutor(max_workers=processos, mp_context=ctx, initializer=iniciar,
                             initargs=(portao, frequencia, somente_web)) as pool:
        while time.monotonic() < prazo:
            tamanho = 2 if amostra else min(96, processos * 8) if miniaturas else processos * 4
            tarefas = fila(banco, tamanho, amostra, cursor, limite_id)
            if not tarefas:
                if amostra or miniaturas:
                    break
                limite = f" AND f.id<={int(limite_id)}" if limite_id is not None else ""
                proximo = banco.execute("SELECT min(e.retry_at) " + ASSOCIACOES + FALTANTE + limite).fetchone()[0]
                if not proximo or time.monotonic() + max(0, proximo - time.time()) >= prazo:
                    break
                time.sleep(min(60, max(1, proximo - time.time())))
                continue
            metadados = {}
            if lote_api:
                try:
                    metadados = drive.metadados_lote([t[1] for t in tarefas])
                    if not metadados:
                        lote_api = False
                except FalhaCapa as falha:
                    print(f"Metadados: {falha.motivo}.", flush=True)
                    time.sleep(min(60, max(5, falha.espera)))
                    continue
            lote = [pool.submit(tarefa, item, aceitar_primeira, metadados.get(item[1]), miniaturas) for item in tarefas]
            salvas = 0
            for futuro in as_completed(lote):
                resultado = futuro.result()
                ok, causa, duracao = salvar(banco, resultado)
                if amostra or (not ok and erros[causa] < 2):
                    id, _, _, formato = resultado[0]
                    print(f"#{id} {formato}: {len(resultado[1]) if ok else causa} em {duracao:.1f} s", flush=True)
                if ok:
                    completadas += 1
                    salvas += 1
                else:
                    erros[causa] += 1
            print(f"Lote: {salvas}/{len(lote)}. Extraídas nesta execução: {completadas}.", flush=True)
            if cursor is not None:
                cursor = tarefas[-1][0]
            if amostra:
                break
    return mostrar(banco, final=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--minutos", type=int, default=500, choices=range(1, 551), metavar="1–550")
    parser.add_argument("--processos", type=int, default=10, choices=range(1, 17), metavar="1–16")
    parser.add_argument("--frequencia", type=float, default=10)
    parser.add_argument("--espera-inicial", type=int, default=0, metavar="SEGUNDOS")
    parser.add_argument("--amostra", action="store_true")
    parser.add_argument("--miniaturas", action="store_true")
    parser.add_argument("--somente-link-web", action="store_true")
    parser.add_argument("--ate-id", type=int)
    parser.add_argument("--aceitar-primeira", action="store_true")
    parser.add_argument("--refazer-pendencias", action="store_true")
    args = parser.parse_args()
    if not 0.1 <= args.frequencia <= 25:
        parser.error("A frequência deve ficar entre 0,1 e 25 solicitações/s.")
    if not 0 <= args.espera_inicial < args.minutos * 60:
        parser.error("A espera inicial deve caber no prazo da execução.")
    if args.ate_id is not None and args.ate_id <= 0:
        parser.error("O limite de ID precisa ser positivo.")
    caminho = DADOS / "estante.sqlite3"
    if not caminho.is_file():
        parser.error("O acervo precisa estar indexado.")
    (DADOS / "metadados" / "capas-temp").mkdir(parents=True, exist_ok=True)
    with sqlite3.connect(caminho, timeout=15) as banco:
        banco.execute("PRAGMA foreign_keys=ON")
        banco.executescript((RAIZ / "src" / "capas.sql").read_text(encoding="utf-8"))
        if args.refazer_pendencias:
            with banco:
                banco.execute("UPDATE file_cover_failures SET retry_at=0")
        executar(banco, args.minutos, args.processos, args.frequencia, args.amostra, args.aceitar_primeira,
                 args.espera_inicial, args.miniaturas, args.ate_id, args.somente_link_web)


if __name__ == "__main__":
    main()
