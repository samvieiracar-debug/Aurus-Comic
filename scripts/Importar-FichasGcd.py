"""Importa fichas públicas do GCD por ID editorial. Não acessa os arquivos do Drive."""

import argparse
from collections import defaultdict
from contextlib import closing, contextmanager
from pathlib import Path
import json
import re
import shutil
import sqlite3
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import zipfile


ROOT = Path(__file__).resolve().parent.parent
CATALOG = ROOT / 'dados' / 'estante.sqlite3'
DETAILS = ROOT / 'dados' / 'metadados' / 'gcd-detalhes.sqlite'


def unicos(itens):
    limpos = (re.sub(r'\s+\(credited\)$', '', item.strip(), flags=re.I) for item in itens if isinstance(item, str))
    return list(dict.fromkeys(item for item in limpos if item.casefold() not in ('', '?', 'none', 'unknown')))


def ids_vinculados(colecao, confirmados=False):
    if confirmados:
        referencia = "COALESCE(r.gcd_id,CASE WHEN i.provider='gcd' AND i.needs_review=0 THEN i.gcd_id END)"
    else:
        referencia = "COALESCE(r.gcd_id,i.gcd_id,m.gcd_id)"
    sql = f'''SELECT {referencia}
             FROM drive_files f LEFT JOIN issues i ON f.issue_id=i.id
             LEFT JOIN gcd_cover_matches m ON m.file_id=f.id
                AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
             LEFT JOIN file_release_matches r ON r.file_id=f.id AND r.version=f.version
                AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
             WHERE f.available=1'''
    parametros = ()
    if colecao:
        sql += " AND (instr(f.folder, ?) > 0 OR f.folder LIKE ?)"
        parametros = (f' / {colecao} / ', f'% / {colecao}')
    with sqlite3.connect(CATALOG.as_uri() + '?mode=ro', uri=True) as banco:
        return [id for (id,) in banco.execute(sql, parametros)]


def texto_creditos(creditos):
    return creditos.split(';') if isinstance(creditos, str) else creditos or []


def ler_parquet(arquivos, ids):
    import duckdb

    with duckdb.connect() as conexao:
        linhas = conexao.execute('''
            SELECT issue_id, story_title, story_script, story_pencils, story_inks
            FROM read_parquet(?, union_by_name = true)
            WHERE story_type = 'comic story' AND issue_id IN (SELECT unnest(?))
            ORDER BY issue_id, story_sequence_number
        ''', [arquivos, sorted(ids)]).fetchall()
    catalogo = defaultdict(lambda: dict(description='', writers=[], artists=[], stories=[], source='gcdata'))
    for id, titulo, roteiro, lapis, tinta in linhas:
        ficha = catalogo[id]
        ficha['stories'].append(titulo)
        ficha['writers'].extend(texto_creditos(roteiro))
        ficha['artists'].extend(texto_creditos(lapis) + texto_creditos(tinta))
    for ficha in catalogo.values():
        for chave in ('stories', 'writers', 'artists'):
            ficha[chave] = unicos(ficha[chave])
    return catalogo


def data_editorial(valor):
    if not isinstance(valor, str):
        return None
    partes = valor.strip().split('-')
    if not re.fullmatch(r'[1-9]\d{3}', partes[0]):
        return None
    data = partes[:1]
    for parte, padrao in zip(partes[1:], (r'0[1-9]|1[0-2]', r'0[1-9]|[12]\d|3[01]')):
        if not re.fullmatch(padrao, parte):
            break
        data.append(parte)
    return '-'.join(data)


@contextmanager
def abrir_dump(caminho):
    caminho = Path(caminho).resolve(strict=True)
    if caminho.suffix.lower() != '.zip':
        yield caminho
        return
    with zipfile.ZipFile(caminho) as zipado:
        bancos = [item for item in zipado.infolist() if not item.is_dir() and
                  Path(item.filename).suffix.lower() in ('.sqlite', '.sqlite3', '.db')]
        if len(bancos) != 1:
            raise ValueError('O ZIP precisa conter um único banco SQLite do GCD.')
        if bancos[0].file_size > shutil.disk_usage(DETAILS.parent).free:
            raise ValueError('Espaço insuficiente em disco para extrair o dump SQLite.')
        with tempfile.TemporaryDirectory(prefix='gcd-dump-', dir=DETAILS.parent) as pasta:
            banco = Path(pasta) / 'gcd.sqlite'
            with zipado.open(bancos[0]) as origem, banco.open('wb') as destino:
                shutil.copyfileobj(origem, destino, 4 * 1024 * 1024)
            yield banco


def ler_fichas_do_dump(arquivo, ids):
    fichas = {}
    sinopses = defaultdict(list)
    arquivo = Path(arquivo).resolve(strict=True)
    with closing(sqlite3.connect(arquivo.as_uri() + '?mode=ro', uri=True)) as banco:
        tabelas = {nome for (nome,) in banco.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        if not {'gcd_issue', 'gcd_story'} <= tabelas:
            raise ValueError('O arquivo precisa ser o dump oficial com as tabelas gcd_issue e gcd_story.')
        banco.execute('CREATE TEMP TABLE escolhidas(id INTEGER PRIMARY KEY)')
        banco.executemany('INSERT INTO escolhidas VALUES(?)', [(id,) for id in ids])
        for id, venda, capa in banco.execute('''
            SELECT i.id, i.on_sale_date, i.key_date FROM escolhidas e
            JOIN gcd_issue i ON i.id=e.id WHERE i.deleted=0
        '''):
            lancamento, capa = data_editorial(venda), data_editorial(capa)
            usar_capa = capa and (not lancamento or (len(capa) > len(lancamento) and capa.startswith(lancamento)))
            fichas[id] = dict(description='', writers=[], artists=[], stories=[], source='gcd',
                              release_date=capa if usar_capa else lancamento,
                              release_date_source='cover' if usar_capa else 'on_sale' if lancamento else None)
        for id, titulo, sinopse, roteiro, lapis, tinta in banco.execute('''
            SELECT h.issue_id, h.title, h.synopsis, h.script, h.pencils, h.inks
            FROM escolhidas e CROSS JOIN gcd_issue i ON i.id=e.id AND i.deleted=0
            JOIN gcd_story h ON h.issue_id=i.id
            WHERE h.deleted=0 AND h.type_id=19 ORDER BY h.issue_id,h.sequence_number,h.id
        '''):
            fichas[id]['stories'].append(titulo)
            fichas[id]['writers'].extend(texto_creditos(roteiro))
            fichas[id]['artists'].extend(texto_creditos(lapis) + texto_creditos(tinta))
            sinopses[id].append(sinopse)
        if {'gcd_story_credit', 'gcd_creator_name_detail'} <= tabelas:
            for id, tipo, nome in banco.execute('''
                SELECT h.issue_id, c.credit_type_id, COALESCE(NULLIF(trim(c.credited_as),''), n.name)
                FROM escolhidas e CROSS JOIN gcd_issue i ON i.id=e.id AND i.deleted=0
                JOIN gcd_story h ON h.issue_id=i.id
                JOIN gcd_story_credit c ON c.story_id=h.id AND c.deleted=0
                JOIN gcd_creator_name_detail n ON n.id=c.creator_id AND n.deleted=0
                WHERE h.deleted=0 AND h.type_id=19 AND c.credit_type_id IN (1,2,3)
                ORDER BY h.issue_id,h.sequence_number,h.id,c.id
            '''):
                fichas[id]['writers' if tipo == 1 else 'artists'].append(nome)
    for id, ficha in fichas.items():
        ficha['description'] = '\n\n'.join(unicos(sinopses[id]))
        for chave in ('stories', 'writers', 'artists'):
            ficha[chave] = unicos(ficha[chave])
    return fichas


def consultar_series(ids, limite):
    with sqlite3.connect((DETAILS.parent / 'gcd.sqlite').as_uri() + '?mode=ro', uri=True) as banco:
        banco.execute('CREATE TEMP TABLE escolhidas(id INTEGER PRIMARY KEY)')
        banco.executemany('INSERT INTO escolhidas VALUES(?)', [(id,) for id in ids])
        series = [serie for (serie,) in banco.execute('SELECT DISTINCT series_id FROM issue JOIN escolhidas USING(id) ORDER BY series_id')]
    restantes = limite
    for serie in series:
        url = f'https://www.comics.org/api/series/{serie}/overview/'
        fichas = {}
        while url and restantes:
            endereco = urllib.parse.urlsplit(url)
            if (endereco.scheme, endereco.netloc, endereco.path) != ('https', 'www.comics.org', f'/api/series/{serie}/overview/'):
                raise ValueError('Paginação fora do GCD.')
            pedido = urllib.request.Request(url, headers={'Accept': 'application/json', 'User-Agent': 'Aurus Comic/0.1'})
            restantes -= 1
            try:
                with urllib.request.urlopen(pedido, timeout=14) as resposta:
                    pagina = json.load(resposta)
            except urllib.error.HTTPError as erro:
                if erro.code == 429:
                    print('Cota do GCD atingida. As fichas salvas continuam disponíveis.')
                    yield fichas
                    return
                if erro.code in (403, 404):
                    break
                raise
            for edicao in pagina['results']:
                id = edicao['issue_id']
                historia = edicao.get('longest_story')
                if id in ids and historia:
                    fichas[id] = dict(description=(historia.get('synopsis') or '').strip(),
                                      writers=unicos(texto_creditos(historia.get('script'))),
                                      artists=unicos(texto_creditos(historia.get('pencils')) + texto_creditos(historia.get('inks'))),
                                      stories=unicos([historia.get('title')]), source='gcd')
            url = pagina.get('next')
        yield fichas
        if not restantes:
            break


def salvar(banco, fichas, dump=False):
    with banco:
        for id, ficha in fichas.items():
            row = banco.execute('SELECT details FROM issue_details WHERE gcd_id=?', (id,)).fetchone()
            if row:
                existente = json.loads(row[0])
                ficha = {**existente, **{key: existente.get(key) or value for key, value in ficha.items()}}
                if dump and fichas[id]['description']:
                    ficha['description'] = fichas[id]['description']
                if existente.get('source') == 'gcdata' or ficha.get('source') == 'gcdata':
                    ficha['source'] = 'gcdata'
                for key in ('writers', 'artists', 'stories'):
                    ficha[key] = unicos((existente.get(key) or []) + (fichas[id].get(key) or []))
            banco.execute('INSERT OR REPLACE INTO issue_details VALUES (?,?)', (id, json.dumps(ficha, ensure_ascii=False)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--parquet', nargs='+', help='Arquivos Parquet do snapshot licenciado do gcdata.org.')
    parser.add_argument('--dump-sqlite', help='Arquivo SQLite oficial do GCD para importar sinopses, créditos e datas.')
    parser.add_argument('--colecao', help='Limita a consulta a uma coleção existente da estante.')
    parser.add_argument('--buscar-sinopses', type=int, metavar='LIMITE', help='Consulta até 15 páginas da API oficial do GCD para a coleção informada.')
    args = parser.parse_args()
    if not args.parquet and not args.dump_sqlite and args.buscar_sinopses is None:
        parser.error('Informe --parquet, --dump-sqlite ou --buscar-sinopses.')
    if args.buscar_sinopses is not None and (not args.colecao or not 1 <= args.buscar_sinopses <= 15):
        parser.error('Informe --colecao e um limite entre 1 e 15 para buscar sinopses.')
    vinculos = ids_vinculados(args.colecao, confirmados=bool(args.dump_sqlite))
    ids = {id for id in vinculos if id is not None}
    with sqlite3.connect(DETAILS, timeout=10) as banco:
        banco.execute('CREATE TABLE IF NOT EXISTS issue_details(gcd_id INTEGER PRIMARY KEY, details TEXT NOT NULL)')
        if args.parquet:
            salvar(banco, ler_parquet(args.parquet, ids))
        if args.dump_sqlite:
            with abrir_dump(args.dump_sqlite) as arquivo:
                fichas = ler_fichas_do_dump(arquivo, ids)
            salvar(banco, fichas, dump=True)
            print(f'{sum(id in fichas for id in vinculos)} de {len(vinculos)} arquivos com edição confirmada no dump. '
                  f'{sum(id is None for id in vinculos)} aguardam confirmação da edição. '
                  f'{sum(id is not None and id not in fichas for id in vinculos)} têm ID ausente no dump.')
        if args.buscar_sinopses is not None:
            completos = {id for (id,) in banco.execute("SELECT gcd_id FROM issue_details WHERE json_extract(details,'$.description')<>''")}
            for fichas in consultar_series(ids - completos, args.buscar_sinopses):
                salvar(banco, fichas)
        total, com_creditos, com_sinopse = banco.execute('''
            SELECT count(*), sum(json_array_length(details,'$.writers')+json_array_length(details,'$.artists')>0),
                sum(json_extract(details,'$.description')<>'') FROM issue_details
        ''').fetchone()
    print(f'{total} fichas do GCD no SQLite, {com_creditos or 0} com créditos e {com_sinopse or 0} com sinopse.')


if __name__ == '__main__':
    main()
