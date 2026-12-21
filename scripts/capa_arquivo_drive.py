"""Obtém a arte da capa por intervalos de bytes, sem manter a HQ no computador."""

from collections import OrderedDict
from contextlib import closing
from email.parser import BytesParser
from html.parser import HTMLParser
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import tarfile
import tempfile
from threading import Timer
import time
from urllib.parse import parse_qsl, urlencode, urljoin, urlsplit, urlunsplit
import xml.etree.ElementTree as ET
import zipfile

from PIL import Image, ImageOps, ImageStat
import pypdfium2 as pdfium
import rarfile
import requests


DRIVE = "https://www.googleapis.com/drive/v3/files/"
CAMPOS = "size,version,trashed,capabilities(canDownload),resourceKey,shortcutDetails(targetId,targetResourceKey),thumbnailLink,webContentLink"
HOSTS_DRIVE = {"drive.usercontent.google.com", "drive.google.com", "drive.googleusercontent.com", "content.googleapis.com"}
BLOCO = 512 * 1024
MAX_COVER = 32 * 1024 * 1024
MAX_TEMP = 320 * 1024 * 1024
IMAGENS = {".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp", ".avif"}
ARCHIVES = {".cbz", ".zip", ".cbr", ".rar", ".tar", ".cbt"}
Image.MAX_IMAGE_PIXELS = 32_000_000
rarfile.BSDTAR_TOOL = str(Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "tar.exe")


class FalhaCapa(Exception):
    def __init__(self, motivo, espera=0):
        super().__init__(motivo)
        self.motivo, self.espera = motivo, espera


class FormularioDrive(HTMLParser):
    def __init__(self):
        super().__init__()
        self.acao = ""
        self.metodo = ""
        self.dentro = False
        self.campos = {}

    def handle_starttag(self, tag, attributes):
        attrs = dict(attributes)
        if tag == "form" and attrs.get("id") == "download-form":
            self.acao = attrs.get("action", "")
            self.metodo = attrs.get("method", "get").casefold()
            self.dentro = True
        if tag == "input" and self.dentro and attrs.get("type") == "hidden":
            self.campos[attrs.get("name", "")] = attrs.get("value", "")

    def handle_endtag(self, tag):
        if tag == "form":
            self.dentro = False


def confirmar_tamanho(html, id):
    texto = html.decode("utf-8", errors="replace")
    aviso = texto.casefold()
    if "too large for google to scan" not in aviso or any(
        sinal in aviso for sinal in ("infected", "contains malware", "acknowledgeabuse", "request access")
    ):
        return None
    form = FormularioDrive()
    form.feed(texto)
    destino = urlsplit(form.acao)
    if (form.metodo != "get" or destino.scheme != "https" or destino.netloc != "drive.usercontent.google.com"
            or destino.path != "/download" or form.campos.get("id") != id
            or form.campos.get("export") != "download" or not form.campos.get("confirm")
            or not set(form.campos).issubset({"id", "export", "confirm", "uuid", "resourcekey", "at"})):
        return None
    query = dict(parse_qsl(destino.query))
    if query:
        return None
    return urlunsplit((destino.scheme, destino.netloc, destino.path, urlencode(form.campos), ""))


class Drive:
    def __init__(self, dados, portao, frequencia):
        self.portao = portao
        self.intervalo = 1 / frequencia
        self.sessao = requests.Session()
        self.sessao.headers.update({"User-Agent": "EstanteHQ/0.1 (personal library)", "Accept-Encoding": "identity"})
        self.web = {}
        self.somente_web = False
        arquivo = os.environ.get("ESTANTEHQ_DRIVE_API_KEY_FILE") or dados / "credenciais/drive-api-key.txt"
        token = os.environ.get("ESTANTEHQ_DRIVE_ACCESS_TOKEN", "").strip()
        oauth = Path(os.environ.get("ESTANTEHQ_DRIVE_OAUTH_FILE") or dados / "credenciais/drive-oauth.json")
        self.oauth = json.loads(oauth.read_text(encoding="utf-8-sig")) if not token and oauth.is_file() else None
        self.expira = 0
        if token:
            self.cabecalho = {"Authorization": f"Bearer {token}"}
        elif self.oauth:
            self.cabecalho = {}
        else:
            self.cabecalho = {
                "X-Goog-Api-Key": os.environ.get("ESTANTEHQ_DRIVE_API_KEY") or Path(arquivo).read_text(encoding="utf-8-sig").strip()
            }

    @property
    def auth(self):
        if self.oauth and time.monotonic() >= self.expira:
            with self.sessao.post("https://oauth2.googleapis.com/token", data={
                "grant_type": "refresh_token",
                "refresh_token": self.oauth["refresh_token"],
                "client_id": self.oauth["client_id"],
                "client_secret": self.oauth["client_secret"],
            }, timeout=(5, 15), allow_redirects=False) as resposta:
                if resposta.status_code != 200:
                    raise FalhaCapa("autorizacao_drive", 300)
                nova = resposta.json()
            self.cabecalho = {"Authorization": f"Bearer {nova['access_token']}"}
            self.expira = time.monotonic() + max(60, int(nova.get("expires_in", 3600)) - 60)
        return self.cabecalho

    def aguardar(self):
        # O limite é compartilhado por todos os renderizadores, inclusive durante pausas do Drive.
        while True:
            with self.portao.get_lock():
                agora = time.monotonic()
                if self.portao[1] > agora:
                    espera = self.portao[1] - agora
                else:
                    vez = max(agora, self.portao[0])
                    if len(self.portao) > 2 and vez >= self.portao[2]:
                        raise FalhaCapa("prazo_encerrado")
                    self.portao[0] = vez + self.intervalo
                    break
                if len(self.portao) > 2 and agora + espera >= self.portao[2]:
                    raise FalhaCapa("prazo_encerrado")
            time.sleep(min(espera, 2))
        time.sleep(max(0, vez - time.monotonic()))

    def pausa(self, segundos):
        with self.portao.get_lock():
            agora = time.monotonic()
            if len(self.portao) > 3 and self.portao[1] <= agora:
                self.portao[3] = min(self.portao[3] + 1, 3)
                segundos *= 2 ** int(self.portao[3] - 1)
            self.portao[1] = max(self.portao[1], agora + segundos)

    def get(self, id, recursos, params, intervalo=None):
        if not re.fullmatch(r"[A-Za-z0-9_-]+", id):
            raise FalhaCapa("id_invalido")
        cab = dict(self.auth)
        if recursos:
            cab["X-Goog-Drive-Resource-Keys"] = ",".join(
                f"{item}/{chave}" for item, chave in recursos.items()
                if re.fullmatch(r"[A-Za-z0-9_-]+", item) and re.fullmatch(r"[A-Za-z0-9_-]+", chave)
            )
        if intervalo is not None:
            cab["Range"] = f"bytes={intervalo[0]}-{intervalo[1]}"
        self.aguardar()
        try:
            resposta = self.sessao.get(DRIVE + id, params={"supportsAllDrives": "true", **params},
                headers=cab, timeout=(6, 20), stream=True, allow_redirects=False)
            if intervalo is not None and resposta.is_redirect:
                destino = resposta.headers.get("Location", "")
                resposta.close()
                u = urlsplit(destino)
                if u.scheme != "https" or u.netloc not in ("drive.usercontent.google.com", "drive.google.com", "content.googleapis.com"):
                    raise FalhaCapa("redirecionamento")
                # O endereço emitido pelo Drive é temporário. A chave fica no endpoint oficial.
                self.aguardar()
                resposta = self.sessao.get(destino, headers={"Range": cab["Range"]},
                    timeout=(6, 20), stream=True, allow_redirects=False)
        except requests.RequestException:
            raise FalhaCapa("rede", 20) from None
        if resposta.ok and resposta.status_code < 300:
            if params.get("alt") == "media" and len(self.portao) > 3:
                with self.portao.get_lock():
                    self.portao[3] = 0
            return resposta
        with resposta:
            status = resposta.status_code
            if status in (401, 403, 429) or status >= 500:
                try:
                    corpo = resposta.raw.read(8192, decode_content=True).lower()
                except OSError:
                    corpo = b""
                if b"may be sending automated queries" in corpo:
                    self.pausa(180)
                    raise FalhaCapa("drive_trafego_automatizado", 180)
                if status == 429 or b"ratelimitexceeded" in corpo:
                    cabecalho = resposta.headers.get("Retry-After", "")
                    atraso = max(25, int(cabecalho)) if cabecalho.isascii() and cabecalho.isdecimal() else 90
                    self.pausa(atraso)
                    raise FalhaCapa("limite_drive", atraso)
                if b"downloadquotaexceeded" in corpo:
                    raise FalhaCapa("cota_do_arquivo", 600)
                if status >= 500:
                    raise FalhaCapa(f"drive_{status}", 30)
            raise FalhaCapa(f"drive_{status}")

    def metadados(self, id, recursos):
        with self.get(id, recursos, {"fields": CAMPOS}) as resposta:
            item = resposta.json()
        return self.recursos(id, item, recursos)

    @staticmethod
    def recursos(id, item, recursos):
        if item.get("trashed"):
            raise FalhaCapa("arquivo_removido")
        if item.get("resourceKey"):
            recursos[id] = item["resourceKey"]
        return item

    def metadados_lote(self, ids, campos=CAMPOS):
        if len(ids) > 100 or any(not re.fullmatch(r"[A-Za-z0-9_-]+", id) for id in ids):
            raise ValueError("Lote inválido")
        partes = []
        query = urlencode({"supportsAllDrives": "true", "fields": campos})
        for ordem, id in enumerate(ids):
            partes.append("--estante-capas\r\nContent-Type: application/http\r\n"
                          f"Content-ID: <item-{ordem}>\r\n\r\n"
                          f"GET /drive/v3/files/{id}?{query} HTTP/1.1\r\n"
                          "Accept: application/json\r\n\r\n")
        partes.append("--estante-capas--\r\n")
        self.aguardar()
        try:
            resposta = self.sessao.post("https://www.googleapis.com/batch/drive/v3",
                headers={**self.auth, "Content-Type": "multipart/mixed; boundary=estante-capas"},
                data="".join(partes).encode("ascii"), timeout=(6, 25), allow_redirects=False)
        except requests.RequestException:
            raise FalhaCapa("rede_lote", 30) from None
        with resposta:
            tipo = resposta.headers.get("Content-Type", "")
            if resposta.status_code == 429 or b"may be sending automated queries" in resposta.content.lower():
                self.pausa(90)
                raise FalhaCapa("limite_drive", 90)
            if resposta.status_code in (400, 401, 403, 404, 405):
                return {}
            if resposta.status_code != 200 or not tipo.startswith("multipart/mixed"):
                raise FalhaCapa("resposta_lote_invalida", 30)
            envelope = BytesParser().parsebytes(f"Content-Type: {tipo}\r\n\r\n".encode("ascii") + resposta.content)
        retorno = {}
        for parte in envelope.get_payload():
            if not isinstance(parte, str):
                item = re.search(r"item-(\d+)", parte.get("Content-ID", ""))
                if not item or int(item[1]) >= len(ids):
                    continue
                conteudo = parte.get_payload(decode=True)
                cab, _, corpo = conteudo.partition(b"\r\n\r\n")
                if not corpo:
                    cab, _, corpo = conteudo.partition(b"\n\n")
                status = cab.split(None, 2)[1:2]
                if status == [b"200"]:
                    try:
                        retorno[ids[int(item[1])]] = json.loads(corpo)
                    except ValueError:
                        pass
                elif status == [b"404"]:
                    retorno[ids[int(item[1])]] = {"trashed": True}
                elif status == [b"429"]:
                    self.pausa(90)
                    raise FalhaCapa("limite_drive", 90)
        return retorno

    def trecho(self, id, recursos, inicio, fim, tamanho):
        with self.midia(id, recursos, (inicio, fim)) as resposta:
            if resposta.status_code != 206:
                if resposta.status_code == 200 and inicio == 0 and fim == tamanho - 1:
                    pass
                else:
                    raise FalhaCapa("sem_intervalos")
            elif resposta.headers.get("Content-Range") != f"bytes {inicio}-{fim}/{tamanho}":
                raise FalhaCapa("intervalo_inconsistente")
            try:
                dados = resposta.raw.read(fim - inicio + 2, decode_content=False)
            except OSError:
                raise FalhaCapa("rede", 20) from None
            if len(dados) != fim - inicio + 1:
                raise FalhaCapa("bytes_incompletos", 20)
            return dados

    def midia(self, id, recursos, intervalo=None):
        # webContentLink já é entregue pelo Drive somente quando este item permite download.
        url = self.web.get(id)
        for _ in range(5):
            if not url:
                break
            u = urlsplit(url)
            if u.scheme != "https" or u.netloc not in HOSTS_DRIVE:
                break
            headers = {"Range": f"bytes={intervalo[0]}-{intervalo[1]}"} if intervalo else {}
            self.aguardar()
            try:
                res = self.sessao.get(url, headers=headers, timeout=(6, 20), stream=True, allow_redirects=False)
            except requests.RequestException:
                break
            if res.is_redirect:
                url = urljoin(url, res.headers.get("Location", ""))
                res.close()
                continue
            if res.status_code == 429:
                res.close()
                self.pausa(90)
                raise FalhaCapa("limite_drive", 90)
            tipo = res.headers.get("Content-Type", "").split(";")[0]
            if res.status_code in (200, 206) and tipo and not tipo.startswith(("text/", "application/json")):
                self.web[id] = url
                return res
            if res.status_code == 200 and tipo == "text/html" and u.netloc == "drive.usercontent.google.com":
                with res:
                    proxima = confirmar_tamanho(res.raw.read(32 * 1024), id)
                if proxima and proxima != url:
                    url = proxima
                    continue
            res.close()
            break
        self.web.pop(id, None)
        if self.somente_web:
            raise FalhaCapa("link_web_indisponivel")
        return self.get(id, recursos, {"alt": "media"}, intervalo)

    def miniatura(self, url):
        if not url:
            return None
        u = urlsplit(url)
        if u.scheme != "https" or u.netloc not in (
            "lh3.googleusercontent.com", "lh4.googleusercontent.com", "lh5.googleusercontent.com",
            "lh6.googleusercontent.com", "drive.google.com"
        ):
            return None
        self.aguardar()
        try:
            with self.sessao.get(url, timeout=(5, 8), stream=True, allow_redirects=False) as res:
                if res.status_code == 429:
                    self.pausa(60)
                    return None
                if res.status_code != 200 or not res.headers.get("Content-Type", "").startswith("image/"):
                    return None
                dados = res.raw.read(2 * 1024 * 1024 + 1)
                if len(dados) <= 2 * 1024 * 1024:
                    with Image.open(io.BytesIO(dados)) as foto:
                        if imagem_visivel(foto):
                            return jpeg(foto)
        except (requests.RequestException, OSError, ValueError):
            pass


class ArquivoRemoto(io.RawIOBase):
    def __init__(self, drive, id, recursos, tamanho):
        self.drive, self.id, self.recursos, self.tamanho = drive, id, recursos, tamanho
        self.posicao, self.transferidos = 0, 0
        self.cache = OrderedDict()
        self.falha = None

    def readable(self):
        return True

    def seekable(self):
        return True

    def seek(self, deslocamento, whence=io.SEEK_SET):
        base = {io.SEEK_SET: 0, io.SEEK_CUR: self.posicao, io.SEEK_END: self.tamanho}[whence]
        if base + deslocamento < 0:
            raise ValueError("Posição negativa")
        self.posicao = base + deslocamento
        return self.posicao

    def tell(self):
        return self.posicao

    def buscar(self, inicio, fim):
        if self.transferidos + fim - inicio > MAX_COVER + 2 * BLOCO:
            raise FalhaCapa("limite_de_bytes")
        try:
            dados = self.drive.trecho(self.id, self.recursos, inicio, fim - 1, self.tamanho)
        except FalhaCapa as falha:
            self.falha = falha
            raise
        self.transferidos += len(dados)
        for off in range(0, len(dados), BLOCO):
            self.cache[(inicio + off) // BLOCO] = dados[off:off + BLOCO]
        while len(self.cache) > 80:
            self.cache.popitem(last=False)

    def read(self, size=-1):
        inicio = min(self.posicao, self.tamanho)
        fim = self.tamanho if size < 0 else min(inicio + size, self.tamanho)
        if fim <= inicio:
            return b""
        if fim - inicio > MAX_COVER:
            raise FalhaCapa("limite_de_bytes")
        primeiro, ultimo = inicio // BLOCO, (fim - 1) // BLOCO
        saida = bytearray()
        bloco = primeiro
        while bloco <= ultimo:
            if bloco not in self.cache:
                proximo = bloco + 1
                while proximo <= ultimo and proximo not in self.cache:
                    proximo += 1
                self.buscar(bloco * BLOCO, min(proximo * BLOCO, self.tamanho))
            partes = self.cache[bloco]
            self.cache.move_to_end(bloco)
            de = max(inicio - bloco * BLOCO, 0)
            ate = min(fim - bloco * BLOCO, len(partes))
            saida.extend(partes[de:ate])
            bloco += 1
        self.posicao += len(saida)
        return bytes(saida)

    def readinto(self, destino):
        try:
            buffer = memoryview(destino).cast("B")
            dados = self.read(len(buffer))
            buffer[:len(dados)] = dados
            return len(dados)
        except FalhaCapa as erro:
            # O callback nativo espera zero quando a leitura falha.
            self.falha = erro
            return 0


def imagem_visivel(imagem):
    if min(imagem.size) < 70:
        return False
    amostra = imagem.convert("L").resize((96, 96))
    histograma = amostra.histogram()
    proporcao = sum(histograma[10:243]) / 9216
    return ImageStat.Stat(amostra).stddev[0] >= 15 and (proporcao >= 0.09 or sum(histograma[:243]) >= 1200)


def jpeg(imagem):
    imagem = ImageOps.exif_transpose(imagem)
    imagem.thumbnail((420, 590), Image.Resampling.LANCZOS)
    if imagem.mode != "RGB":
        transparente = imagem.convert("RGBA")
        fundo = Image.new("RGB", transparente.size, "white")
        fundo.paste(transparente, mask=transparente.getchannel("A"))
        imagem = fundo
    bytes_capa = io.BytesIO()
    imagem.save(bytes_capa, "JPEG", quality=82, optimize=True)
    return bytes_capa.getvalue()


def pdf_capa(arquivo, aceitar_primeira):
    with pdfium.PdfDocument(arquivo) as pdf:
        for indice in range(min(4, len(pdf))):
            with closing(pdf[indice]) as pagina:
                largura, altura = pagina.get_size()
                if min(largura, altura) <= 0:
                    continue
                escala = min(420 / largura, 590 / altura)
                with closing(pagina.render(scale=escala)) as bitmap:
                    imagem = bitmap.to_pil()
                    if imagem_visivel(imagem) or (aceitar_primeira and indice == 0):
                        with closing(pagina.get_textpage()) as texto:
                            palavras = texto.get_text_bounded().casefold()
                        creditos = ("digitalizado por", "escaneado por", "créditos da tradução", "equipe de scan")
                        if any(marca in palavras for marca in creditos) and len(palavras) < 1000:
                            continue
                        return jpeg(imagem), indice + 1
    if getattr(arquivo, "falha", None):
        raise arquivo.falha
    raise FalhaCapa("sem_capa_visivel")


def natural(nome):
    return tuple((1, int(p)) if p.isdecimal() else (0, p) for p in re.split(r"(\d+)", nome.casefold()))


def capa_nomeada(nome):
    nome = re.sub(r"[_-]+", " ", PurePosixPath(nome).stem.casefold())
    return (bool(re.search(r"\b(front\s*cover|capa|cover)\b", nome))
        and not re.search(r"\b(back|contra\s*capa|credits|créditos|inside)\b", nome))


def candidatos(nomes, ler):
    nomes = [n for n in nomes if not n.startswith("__MACOSX/") and not PurePosixPath(n).name.startswith(".")]
    paginas = sorted({n for n in nomes if PurePosixPath(n).suffix.casefold() in IMAGENS}, key=natural)
    xml = next((n for n in nomes if PurePosixPath(n).name.lower() == "comicinfo.xml"), None)
    escolhidas = []
    if paginas and xml:
        try:
            bruto = ler(xml, 192 * 1024)
            if b"<!DOCTYPE" not in bruto.upper():
                for info in ET.fromstring(bruto).findall(".//Pages/Page"):
                    if info.get("Type", "").casefold() in ("frontcover", "cover"):
                        indice = int(info.get("Image", "-1"))
                        if 0 <= indice < len(paginas):
                            escolhidas.append(paginas[indice])
        except (ET.ParseError, ValueError, RuntimeError):
            pass
    escolhidas.extend(n for n in paginas if capa_nomeada(n))
    escolhidas.extend(paginas[:4])
    for nome in dict.fromkeys(escolhidas):
        try:
            with Image.open(io.BytesIO(ler(nome, MAX_COVER))) as imagem:
                if imagem_visivel(imagem):
                    return jpeg(imagem), paginas.index(nome) + 1
        except (OSError, ValueError, Image.DecompressionBombError):
            continue
    return None


def ler_membro(abrir, nome, maximo):
    with abrir(nome) as f:
        dados = f.read(maximo + 1)
        if len(dados) > maximo:
            raise FalhaCapa("imagem_grande")
        return dados


def saida_archive(comando, limite):
    with subprocess.Popen(comando, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)) as proc:
        alarme = Timer(35, proc.kill)
        alarme.daemon = True
        alarme.start()
        try:
            dados = proc.stdout.read(limite + 1)
            if len(dados) > limite:
                proc.kill()
                raise FalhaCapa("saida_archive_grande")
            if proc.wait(timeout=5) != 0:
                raise FalhaCapa("archive_invalido")
            return dados
        finally:
            alarme.cancel()


def rar_local(arquivo, sete_zip=None):
    if sete_zip:
        base = [str(sete_zip), "l", "-slt", "-sccUTF-8", "-p-", "--", str(arquivo)]
        lista = saida_archive(base, 2 * 1024 * 1024).decode("utf-8", errors="replace")
        fichas = lista.replace("\r\n", "\n").partition("\n----------\n")[2].split("\n\n")
        nomes = []
        for ficha in fichas:
            campos = dict(linha.split(" = ", 1) for linha in ficha.splitlines() if " = " in linha)
            if campos.get("Path") and campos.get("Folder") != "+" and campos.get("Encrypted") == "-":
                nomes.append(campos["Path"])
        extrair = [str(sete_zip), "x", "-so", "-bd", "-spd", "-sccUTF-8", "-p-", "--", str(arquivo)]
        capa = candidatos(nomes, lambda nome, limite: saida_archive([*extrair, nome], limite))
    else:
        base = [rarfile.BSDTAR_TOOL, "-tf", str(arquivo)]
        nomes = saida_archive(base, 2 * 1024 * 1024).decode("utf-8", errors="replace").splitlines()
        extrair = [rarfile.BSDTAR_TOOL, "-xOf", str(arquivo), "--"]
        capa = candidatos(nomes, lambda nome, limite: saida_archive([*extrair, nome], limite))
    if capa:
        return capa
    raise FalhaCapa("sem_capa_decodificavel")


def extrair(arquivo, temporarios, profundidade=0, aceitar_primeira=False):
    marca = arquivo.read(1024)
    arquivo.seek(0)
    if b"%PDF-" in marca[:1024]:
        return pdf_capa(arquivo, aceitar_primeira)
    if marca.startswith((b"PK\x03\x04", b"PK\x05\x06")):
        with zipfile.ZipFile(arquivo) as zipado:
            nomes = zipado.namelist()
            capa = candidatos(nomes, lambda n, limite: ler_membro(zipado.open, n, limite))
            if capa:
                return capa
            internos = [n for n in nomes if PurePosixPath(n).suffix.casefold() in ARCHIVES | {".pdf"}]
            if profundidade == 0 and len(internos) == 1 and zipado.getinfo(internos[0]).file_size <= MAX_TEMP:
                with zipado.open(internos[0]) as item, tempfile.TemporaryFile(dir=temporarios) as local:
                    while bloco := item.read(1024 * 1024):
                        local.write(bloco)
                    local.seek(0)
                    return extrair(local, temporarios, profundidade + 1, aceitar_primeira)
    elif marca.startswith(b"Rar!\x1a\x07"):
        with rarfile.RarFile(arquivo) as rar:
            capa = candidatos(rar.namelist(), lambda n, limite: ler_membro(rar.open, n, limite))
            if capa:
                return capa
    elif marca[257:262] == b"ustar" or marca.startswith(b"\x1f\x8b"):
        with tarfile.open(fileobj=arquivo, mode="r:*") as tar:
            membros = {m.name: m for m in tar.getmembers() if m.isfile()}
            capa = candidatos(membros, lambda n, limite: ler_membro(lambda i: tar.extractfile(membros[i]), n, limite))
            if capa:
                return capa
    elif marca.startswith((b"\xff\xd8\xff", b"\x89PNG", b"GIF8", b"RIFF")):
        with Image.open(arquivo) as imagem:
            if imagem_visivel(imagem):
                return jpeg(imagem), 1
    raise FalhaCapa("sem_capa_decodificavel")


def preparar(drive, referencia, temporarios, aceitar_primeira, metadado=None, sete_zip=None):
    _, id, _, formato = referencia
    recursos = {}
    item = drive.recursos(id, metadado, recursos) if metadado is not None else drive.metadados(id, recursos)
    if alvo := item.get("shortcutDetails"):
        id = alvo.get("targetId", "")
        if chave := alvo.get("targetResourceKey"):
            recursos[id] = chave
        item = drive.metadados(id, recursos)
    if (item.get("capabilities") or {}).get("canDownload") is False:
        raise FalhaCapa("sem_permissao_de_download")
    if imagem := drive.miniatura(item.get("thumbnailLink")):
        return imagem, 1
    if item.get("webContentLink"):
        drive.web[id] = item["webContentLink"]
    tamanho = int(item.get("size") or 0)
    if tamanho <= 0:
        raise FalhaCapa("sem_conteudo")
    with ArquivoRemoto(drive, id, recursos, tamanho) as remoto:
        try:
            if sete_zip and remoto.read(8).startswith(b"Rar!\x1a\x07"):
                raise FalhaCapa("rar_precisa_de_preparacao")
            remoto.seek(0)
            return extrair(remoto, temporarios, aceitar_primeira=aceitar_primeira)
        except (pdfium.PdfiumError, rarfile.Error, zipfile.BadZipFile, tarfile.TarError, OSError, FalhaCapa) as erro:
            falha = remoto.falha or erro
            if isinstance(falha, FalhaCapa) and falha.motivo not in (
                "limite_de_bytes", "sem_intervalos", "sem_capa_decodificavel", "rar_precisa_de_preparacao"
            ):
                raise falha
            assinatura = remoto.cache.get(0, b"")[:8]
            archive = assinatura.startswith((b"Rar!\x1a\x07", b"PK\x03\x04")) or formato in ("cbr", "cbz", "cbt", "zip")
            if tamanho > (MAX_TEMP if archive else 16 * 1024 * 1024):
                raise FalhaCapa("capa_excede_leitura_parcial") from None
            remoto.close()
            # Arquivos sólidos ou pequenos sem suporte a intervalos são preparados um por vez.
            with tempfile.TemporaryDirectory(dir=temporarios) as pasta:
                caminho = Path(pasta) / "edicao"
                with caminho.open("wb") as local, drive.midia(id, recursos) as res:
                    copiados = 0
                    for bloco in res.iter_content(1024 * 1024):
                        copiados += len(bloco)
                        if copiados > tamanho:
                            raise FalhaCapa("tamanho_inconsistente")
                        local.write(bloco)
                    if copiados != tamanho:
                        raise FalhaCapa("bytes_incompletos", 20)
                with caminho.open("rb") as local:
                    if sete_zip and local.read(8).startswith(b"Rar!\x1a\x07"):
                        return rar_local(caminho, sete_zip)
                    local.seek(0)
                    try:
                        return extrair(local, temporarios, aceitar_primeira=aceitar_primeira)
                    except (rarfile.Error, FalhaCapa) as erro_local:
                        local.seek(0)
                        if not local.read(8).startswith(b"Rar!\x1a\x07"):
                            raise erro_local
                return rar_local(caminho, sete_zip)
