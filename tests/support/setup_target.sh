#!/bin/bash
# Monte une « cible de test » locale pour les tests d'intégration de Lucarne :
# serveur SSH sans SFTP, shell BusyBox, un compte normal (tcible) et un compte
# admin avec sudo (tadmin), un dossier appartenant à root.
#
# À lancer en root sur Debian/Ubuntu (conteneur CI ou VM jetable) :
#   sudo bash tests/support/setup_target.sh
#   source /tmp/lucarne-target/env
#   cargo test --test ssh
#
# Rien n'est installé hors de /tmp/lucarne-target, /opt/lucarne-bb,
# /etc/lucarne-root et des deux comptes de test.
set -euo pipefail

BASE=${BASE:-/tmp/lucarne-target}
PORT=${LUCARNE_TEST_PORT:-2322}        # cible normale
PORT_UNKNOWN=$((PORT + 1))               # clé d'hôte jamais vue
PORT_CHANGED=$((PORT + 2))               # clé d'hôte « reflashée »
BB=/opt/lucarne-bb

need=()
command -v sshd >/dev/null || [ -x /usr/sbin/sshd ] || need+=(openssh-server)
command -v ssh-keygen >/dev/null || need+=(openssh-client)
command -v busybox >/dev/null || need+=(busybox)
command -v sudo >/dev/null || need+=(sudo)
command -v Xvnc >/dev/null || need+=(tigervnc-standalone-server tigervnc-tools)
command -v openssl >/dev/null || need+=(openssl)
if [ ${#need[@]} -gt 0 ]; then
  apt-get update -qq
  DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "${need[@]}" >/dev/null
fi

mkdir -p "$BASE" /run/sshd "$BB"
cd "$BASE"

# Shell BusyBox avec ses applets, comme sur une cible Buildroot.
busybox --install -s "$BB" 2>/dev/null || true
ln -sf "$(command -v sudo)" "$BB/sudo"
grep -qx "$BB/sh" /etc/shells || echo "$BB/sh" >> /etc/shells

# Clés : hôte (x3) et utilisateur.
for k in host host_unknown host_changed user; do
  [ -f "$k" ] || ssh-keygen -q -t ed25519 -N '' -f "$k"
done

# Comptes.
for u in tcible tadmin; do
  id "$u" >/dev/null 2>&1 || useradd -m -s "$BB/sh" "$u"
  install -d -m 700 -o "$u" "/home/$u/.ssh"
  install -m 600 -o "$u" user.pub "/home/$u/.ssh/authorized_keys"
done
echo 'tcible:tcpw' | chpasswd
echo 'tadmin:tapw' | chpasswd
echo 'tadmin ALL=(ALL) ALL' > /etc/sudoers.d/lucarne-test
chmod 440 /etc/sudoers.d/lucarne-test

# Dossier réservé à root.
install -d -m 755 -o root -g root /etc/lucarne-root
printf '[modbus]\nport=502\n' > /etc/lucarne-root/app.conf; chmod 640 /etc/lucarne-root/app.conf
printf '#!/bin/sh\necho v1\n' > /etc/lucarne-root/run.sh;   chmod 755 /etc/lucarne-root/run.sh

# Trois serveurs SSH, sans SFTP.
start() { # port clé
  cat > "sshd_$1.conf" <<CONF
Port $1
ListenAddress 127.0.0.1
HostKey $BASE/$2
PidFile $BASE/sshd_$1.pid
PasswordAuthentication yes
KbdInteractiveAuthentication no
UsePAM yes
Subsystem sftp /bin/false
SetEnv PATH=$BB
CONF
  [ -f "sshd_$1.pid" ] && kill "$(cat "sshd_$1.pid")" 2>/dev/null || true
  /usr/sbin/sshd -f "$BASE/sshd_$1.conf" -E "$BASE/sshd_$1.log"
}
start "$PORT" host
start "$PORT_UNKNOWN" host_unknown
start "$PORT_CHANGED" host_changed

# Trois écrans TigerVNC : mot de passe seul, sous TLS (X509), sous TLS sans certificat.
[ -f vnc.pem ] || openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj /CN=cible -keyout vnc.key -out vnc.pem 2>/dev/null
echo vncpw | vncpasswd -f > vnc.passwd
chmod 600 vnc.passwd vnc.key
vnc() { # écran port options…
  local d=$1 p=$2; shift 2
  [ -f "vnc_$p.pid" ] && kill "$(cat "vnc_$p.pid")" 2>/dev/null && sleep 1
  Xvnc ":$d" -rfbport "$p" -localhost -geometry 640x400 -depth 24 -PasswordFile "$BASE/vnc.passwd" "$@" >"vnc_$p.log" 2>&1 &
  echo $! > "vnc_$p.pid"
}
vnc 71 5971 -SecurityTypes VncAuth
vnc 72 5972 -SecurityTypes X509Vnc -X509Cert "$BASE/vnc.pem" -X509Key "$BASE/vnc.key"
vnc 73 5973 -SecurityTypes TLSVnc
sleep 2

# known_hosts : la cible normale est connue ; celle « reflashée » est connue
# avec une AUTRE clé (celle de host) ; l'inconnue n'y est pas.
# Lancé avec sudo (GitHub Actions, poste de dev) : les tests tournent ensuite
# sous l'utilisateur d'origine, c'est donc SON known_hosts et lui qui doit
# pouvoir lire la clé cliente et les journaux.
RUN_USER="${SUDO_USER:-$(id -un)}"
RUN_HOME="$(getent passwd "$RUN_USER" | cut -d: -f6)"
KH="${RUN_HOME:-$HOME}/.ssh/known_hosts"
mkdir -p "$(dirname "$KH")"
touch "$KH"
sed -i "/^\[127.0.0.1\]:\($PORT\|$PORT_UNKNOWN\|$PORT_CHANGED\) /d" "$KH"
echo "[127.0.0.1]:$PORT $(cut -d' ' -f1,2 host.pub)" >> "$KH"
echo "[127.0.0.1]:$PORT_CHANGED $(cut -d' ' -f1,2 host.pub)" >> "$KH"
if [ "$RUN_USER" != root ]; then
  chown "$RUN_USER" "$(dirname "$KH")" "$KH" "$BASE/user" "$BASE/user.pub"
  chmod 700 "$(dirname "$KH")"
  chmod 644 "$BASE"/*.log 2>/dev/null || true
fi

cat > env <<ENV
export LUCARNE_TEST_HOST=127.0.0.1
export LUCARNE_TEST_PORT=$PORT
export LUCARNE_TEST_PORT_UNKNOWN=$PORT_UNKNOWN
export LUCARNE_TEST_PORT_CHANGED=$PORT_CHANGED
export LUCARNE_TEST_KEY=$BASE/user
export LUCARNE_TEST_USER=tcible
export LUCARNE_TEST_PASSWORD=tcpw
export LUCARNE_TEST_ADMIN=tadmin
export LUCARNE_TEST_ADMIN_PASSWORD=tapw
export LUCARNE_TEST_ROOT_DIR=/etc/lucarne-root
export LUCARNE_TEST_VNC=5971
export LUCARNE_TEST_VNC_TLS=5972
export LUCARNE_TEST_VNC_ANON=5973
export LUCARNE_TEST_VNC_PASSWORD=vncpw
export LUCARNE_TEST_VNC_CERT=$(openssl x509 -in vnc.pem -noout -fingerprint -sha256 | cut -d= -f2)
ENV
echo "Cible de test prête. Lance :  source $BASE/env && cargo test --test ssh --test vnc"
