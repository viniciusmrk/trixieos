#!/usr/bin/env python3
"""Gravador de imagem TrixieOS (interface grafica).

- Lista somente discos removiveis (pendrive), nunca o disco do sistema.
- Sem confirmacao digitada: o disco selecionado (padrao: sdb, se houver)
  e' gravado direto ao apertar GRAVAR. A senha de administrador e'
  pedida pelo proprio sistema (pkexec / polkit): este programa nao
  recebe, guarda nem registra senha nenhuma.
- Grava com dd, sincroniza e confere com cmp.
- "Usar todo o espaco": estende a particao root ate o fim do disco
  preservando o GUID unico (PARTUUID) e so' cresce o ext4 depois de
  o fsck passar limpo; qualquer falha aborta SEM mexer no fs.
"""

import json
import os
import subprocess
import threading
import tkinter as tk
from tkinter import filedialog, messagebox, ttk

IMAGEM_PADRAO = "/tmp/opencode/img/full.img"

PASTAS_FERRAMENTAS = ["/usr/sbin", "/sbin", "/usr/bin", "/bin"]


def ferramenta(nome):
    """Caminho absoluto de uma ferramenta. O PATH da sessao pode nao ter
    /usr/sbin nem /sbin (onde ficam wipefs, sgdisk, e2fsck...), e entao o
    pkexec falhava antes de pedir a senha."""
    for pasta in PASTAS_FERRAMENTAS:
        caminho = os.path.join(pasta, nome)
        if os.path.isfile(caminho) and os.access(caminho, os.X_OK):
            return caminho
    return nome


def dispositivos_removiveis():
    """Retorna discos removiveis ou USB, sem o disco que contem o sistema."""
    saida = subprocess.run(
        [ferramenta("lsblk"), "-J", "-b", "-d", "-o", "NAME,SIZE,RM,TRAN,MODEL,TYPE"],
        capture_output=True, text=True, check=True,
    ).stdout
    raiz = subprocess.run(
        [ferramenta("findmnt"), "-no", "SOURCE", "/"], capture_output=True, text=True
    ).stdout.strip()
    disco_sistema = subprocess.run(
        [ferramenta("lsblk"), "-no", "PKNAME", raiz], capture_output=True, text=True
    ).stdout.strip() if raiz else ""
    itens = []
    for d in json.loads(saida)["blockdevices"]:
        if d.get("type") != "disk":
            continue
        nome = d["name"]
        if nome == disco_sistema:
            continue
        if not (d.get("rm") or d.get("tran") == "usb"):
            continue
        tamanho_gb = int(d["size"]) / 1e9
        modelo = (d.get("model") or "").strip()
        itens.append((nome, f"/dev/{nome}  {tamanho_gb:.1f} GB  {modelo}"))
    return itens


def caminho_estavel(nome):
    """Caminho /dev/disk/by-id do disco, para nao depender de sdX."""
    pasta = "/dev/disk/by-id"
    if os.path.isdir(pasta):
        for link in os.listdir(pasta):
            if "-part" in link:
                continue
            alvo = os.path.realpath(os.path.join(pasta, link))
            if alvo == f"/dev/{nome}" and link.startswith("usb-"):
                return os.path.join(pasta, link)
    return f"/dev/{nome}"


def desmontar(nome):
    """Desmonta as particoes do disco antes de gravar (sem root)."""
    saida = subprocess.run(
        [ferramenta("lsblk"), "-J", "-o", "NAME,MOUNTPOINTS", f"/dev/{nome}"],
        capture_output=True, text=True,
    ).stdout
    for bloco in json.loads(saida)["blockdevices"]:
        partes = [bloco] + bloco.get("children", [])
        for p in partes:
            for ponto in p.get("mountpoints") or []:
                if ponto:
                    subprocess.run([ferramenta("udisksctl"), "unmount", "-b", f"/dev/{p['name']}"],
                                   capture_output=True)


def inicio_root(imagem, num_part=2):
    """Setor inicial da particao root, lido da imagem (arquivo comum, sem root)."""
    r = subprocess.run([ferramenta("sgdisk"), "-i", str(num_part), imagem],
                       capture_output=True, text=True)
    for linha in r.stdout.splitlines():
        if linha.startswith("First sector"):
            return linha.split(":")[1].split()[0]
    return None


# Um unico script como root: uma so senha (uma chamada ao pkexec).
# Argumentos: $1=disco(by-id) $2=imagem $3=bytes da imagem $4=estender (0/1)
#             $5=setor inicial da root (da imagem) $6=disco kernel (/dev/sdb)
SCRIPT_ROOT = r"""
set -e
DEV="$1"; IMG="$2"; TAM="$3"; EST="$4"; INI="$5"; DEVK="$6"
wipefs -a "$DEV"
dd if="$IMG" of="$DEV" bs=4M conv=fsync status=progress
sync
cmp -n "$TAM" "$IMG" "$DEV"
echo "CMP_OK"
if [ "$EST" = "1" ]; then
  echo "EXPAND: realocando cabeca do GPT para o fim do disco..."
  sgdisk -e "$DEV"

  # GUID unico (PARTUUID) atual da particao 2: preservar na recriacao.
  UG=$(sgdisk -i 2 "$DEV" | sed -n 's/^Partition unique GUID: //p' | tr -d ' \r')
  CURR=$(sgdisk -i 2 "$DEV" | sed -n 's/^First sector: \([0-9]*\).*/\1/p')
  [ -n "$CURR" ] || CURR="$INI"
  LASTUS=$(sgdisk -E "$DEV" | tr -d ' \r')

  # Guarda: a particao 2 tem de ser a ultima (nada pode comecar depois dela).
  OTHER=$(sgdisk -p "$DEV" | awk '$1 ~ /^[0-9]+$/ && $1 != 2 && $2 ~ /^[0-9]+$/ {print $2}' | head -1)
  if [ -n "$OTHER" ] && [ "$OTHER" -gt "$CURR" ] 2>/dev/null; then
    echo "EXPAND_ABORT: existe particao apos a root; imagem intacta (sem expandir)." >&2
    echo "EXPAND_SKIP"
    exit 0
  fi

  echo "EXPAND: recriando particao 2 de $CURR ate $LASTUS (preservando GUID)..."
  sgdisk -d 2 "$DEV"
  if [ -n "$UG" ]; then
    sgdisk -n "2:$CURR:$LASTUS" -t 2:8300 -u 2:"$UG" "$DEV"
  else
    sgdisk -n "2:$CURR:$LASTUS" -t 2:8300 "$DEV"
  fi
  sgdisk -v "$DEV" || { echo "EXPAND_ABORT: GPT invalido apos recriar; fs NAO tocado." >&2; exit 1; }

  partprobe "$DEVK" || true
  udevadm settle || true

  # Resolve o no da particao 2 pelo nome kernel (sdb -> sdb2, nvme0n1 -> nvme0n1p2),
  # esperando o udev criar o no. (Usar sufixo no symlink by-id era o bug antigo.)
  case "$DEVK" in *[0-9]) P2="${DEVK}p2" ;; *) P2="${DEVK}2" ;; esac
  for i in $(seq 1 50); do
    [ -b "$P2" ] && break
    sleep 0.2
  done
  [ -b "$P2" ] || { echo "EXPAND_ABORT: no $P2 nao apareceu apos settle." >&2; exit 1; }

  # Automontagem da area de trabalho pode remontar: desmonta e confere.
  umount "$P2" 2>/dev/null || true
  if findmnt -n -S "$P2" >/dev/null 2>&1; then
    echo "EXPAND_ABORT: $P2 montado; fsck nao roda montado." >&2
    exit 1
  fi

  echo "EXPAND: conferindo o fs antes de crescer..."
  set +e
  e2fsck -f -y "$P2"
  FSCK=$?
  set -e
  if [ "$FSCK" -gt 1 ]; then
    echo "EXPAND_ABORT: e2fsck saiu $FSCK; fs NAO estendido (particao expandida, fs intacto)." >&2
    exit 1
  fi

  PART_BYTES=$(blockdev --getsize64 "$P2")
  echo "EXPAND: crescendo o ext4 ate $PART_BYTES bytes..."
  resize2fs "$P2"

  echo "EXPAND: verificacao final..."
  e2fsck -fn "$P2"
  sgdisk -v "$DEV"
  echo "EXPAND_OK"
fi
"""

class Gravador(tk.Tk):
    def __init__(self):
        super().__init__()
        self.title("Gravador TrixieOS")
        self.geometry("640x400")
        self.configure(bg="#101828")
        self.resizable(False, False)

        self.imagem = tk.StringVar(value=IMAGEM_PADRAO)
        self.dispositivo = tk.StringVar()
        self.usar_tudo = tk.BooleanVar(value=True)
        self.status = tk.StringVar(value="Escolha a imagem e o pendrive.")
        self.progresso = tk.DoubleVar(value=0)
        self.opcoes = []
        self.ultimas_linhas = []

        estilo = ttk.Style(self)
        estilo.theme_use("clam")
        cor = {"bg": "#101828", "fg": "#E6E6E6"}

        tk.Label(self, text="Gravar imagem TrixieOS (sem confirmacao digitada)",
                 font=("Sans", 16, "bold"), bg=cor["bg"], fg="#FFD700").pack(pady=(14, 6))

        quadro = tk.Frame(self, bg=cor["bg"])
        quadro.pack(padx=18, fill="x")

        tk.Label(quadro, text="Imagem:", bg=cor["bg"], fg=cor["fg"]).grid(row=0, column=0, sticky="w")
        tk.Entry(quadro, textvariable=self.imagem, width=52).grid(row=0, column=1, sticky="we", padx=6)
        tk.Button(quadro, text="Procurar", command=self.escolher_imagem).grid(row=0, column=2)

        tk.Label(quadro, text="Disco:", bg=cor["bg"], fg=cor["fg"]).grid(row=1, column=0, sticky="w", pady=8)
        self.combo = ttk.Combobox(quadro, textvariable=self.dispositivo, state="readonly", width=50)
        self.combo.grid(row=1, column=1, sticky="we", padx=6, pady=8)
        tk.Button(quadro, text="Atualizar", command=self.atualizar).grid(row=1, column=2)

        tk.Label(quadro, text="A gravacao apaga TUDO no disco selecionado. Sem caixa de confirmacao: confira o disco acima.",
                 bg=cor["bg"], fg="#FF8888").grid(row=2, column=0, columnspan=3, sticky="w")
        tk.Checkbutton(quadro, text="Usar todo o espaco do pendrive (estende a root)",
                       variable=self.usar_tudo, bg=cor["bg"], fg=cor["fg"],
                       selectcolor="#101828", activebackground=cor["bg"]).grid(row=3, column=0, columnspan=3, sticky="w")

        self.barra = ttk.Progressbar(self, maximum=100, variable=self.progresso)
        self.barra.pack(fill="x", padx=18, pady=(14, 4))
        tk.Label(self, textvariable=self.status, bg=cor["bg"], fg=cor["fg"],
                 wraplength=600, justify="left").pack(padx=18, anchor="w")

        self.botao = tk.Button(self, text="GRAVAR (apaga o pendrive)", bg="#B00020", fg="white",
                               font=("Sans", 11, "bold"), command=self.gravar)
        self.botao.pack(pady=14)

        self.atualizar()

    def atualizar(self):
        self.opcoes = dispositivos_removiveis()
        self.combo["values"] = [texto for _, texto in self.opcoes]
        if self.opcoes:
            # Prefere sdb (disco conhecido do usuario); senao o primeiro.
            indice = 0
            for i, (nome, _) in enumerate(self.opcoes):
                if nome == "sdb":
                    indice = i
                    break
            self.combo.current(indice)
            self.status.set("Disco selecionado. Confira o nome e a imagem, depois GRAVAR.")
        else:
            self.dispositivo.set("")
            self.status.set("Nenhum pendrive/disco removivel encontrado.")

    def escolher_imagem(self):
        caminho = filedialog.askopenfilename(title="Escolha a imagem .img")
        if caminho:
            self.imagem.set(caminho)

    def gravar(self):
        imagem = self.imagem.get().strip()
        if not os.path.isfile(imagem):
            messagebox.showerror("Imagem", "Arquivo de imagem nao encontrado.")
            return
        indice = self.combo.current()
        if indice < 0:
            messagebox.showerror("Pendrive", "Nenhum pendrive selecionado.")
            return
        nome, _ = self.opcoes[indice]
        tamanho = os.path.getsize(imagem)
        # Sem confirmacao digitada nem caixa de dialogo: grava direto no disco da lista.
        self.botao.config(state="disabled")
        threading.Thread(target=self._executar, args=(imagem, nome, tamanho, self.usar_tudo.get()), daemon=True).start()

    def _executar(self, imagem, nome, tamanho, usar_tudo):
        try:
            self._ui(self.status.set, "Desmontando particoes...")
            desmontar(nome)
            alvo = caminho_estavel(nome)
            inicio = inicio_root(imagem)
            if inicio is None:
                self._ui(self.status.set, "Imagem sem a particao root (sgdisk).")
                return
            self._ui(self.status.set, "Pedindo a senha de administrador (uma vez)...")
            proc = subprocess.Popen(
                [ferramenta("pkexec"), "/bin/sh", "-c", SCRIPT_ROOT, "trixieos",
                 alvo, imagem, str(tamanho), "1" if usar_tudo else "0", inicio, f"/dev/{nome}"],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            )
            buffer = ""
            self.ultimas_linhas = []
            while True:
                ch = proc.stderr.read(1)
                if not ch:
                    break
                buffer += ch
                if ch in "\r\n":
                    self._progresso_de(buffer, tamanho)
                    if buffer.strip():
                        self.ultimas_linhas.append(buffer.strip())
                        self.ultimas_linhas = self.ultimas_linhas[-3:]
                    buffer = ""
            saida, _ = proc.communicate()
            if proc.returncode != 0:
                detalhe = " | ".join(self.ultimas_linhas)
                erro = (saida or "").strip()[-160:]
                self._ui(self.status.set, f"Falha (codigo {proc.returncode}). {detalhe or erro}")
                return
            self._ui(self.progresso.set, 100)
            if usar_tudo:
                self._ui(self.status.set, "Gravado, conferido e root estendida. Pode remover o pendrive.")
            else:
                self._ui(self.status.set, "Gravado e conferido. Pode remover o pendrive.")
        except FileNotFoundError as erro:
            self._ui(self.status.set, f"Ferramenta nao encontrada: {erro}")
        finally:
            self._ui(self.botao.config, state="normal")

    def _progresso_de(self, linha, tamanho):
        partes = linha.split()
        if partes and partes[0].isdigit() and tamanho:
            feitos = int(partes[0])
            self._ui(self.progresso.set, min(99.0, feitos * 100.0 / tamanho))

    def _ui(self, fn, *args, **kwargs):
        self.after(0, lambda: fn(*args, **kwargs))


if __name__ == "__main__":
    Gravador().mainloop()
