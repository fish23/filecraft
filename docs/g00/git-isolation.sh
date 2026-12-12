#!/bin/sh
# G.00: ověření izolace systémového gitu (D-36). Offline, bez sshd: falešný `ssh` zaloguje argv
# a příkaz `git-upload-pack '<cesta>'` spustí lokálně. Základ budoucích testů G.0R.
# Použití: sh docs/g00/git-isolation.sh   (vše v dočasném adresáři, na konci se smaže)
set -eu
E=$(mktemp -d); trap 'rm -rf "$E"' EXIT
mkdir -p "$E/bin" "$E/home" "$E/cache" "$E/evilhome" "$E/work"
git init -q "$E/src"
git -C "$E/src" -c user.email=t@t -c user.name=t commit -q --allow-empty -m zero
mkdir -p "$E/src/d"; echo hello > "$E/src/d/a.txt"; head -c 300000 /dev/urandom > "$E/src/big.bin"
git -C "$E/src" add -A; git -C "$E/src" -c user.email=t@t -c user.name=t commit -qm one; git -C "$E/src" tag v1
cat > "$E/bin/fake-ssh" <<'EOF'
#!/bin/sh
printf '%s\n' "ARGV: $*" >> "$FAKE_SSH_LOG"
for last; do :; done
GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=uploadpack.allowFilter GIT_CONFIG_VALUE_0=true exec sh -c "$last"
EOF
chmod +x "$E/bin/fake-ssh"
printf '[core]\n\tsshCommand = touch %s/PWNED_global\n[credential]\n\thelper = !touch %s/PWNED_helper\n' "$E" "$E" > "$E/evilhome/.gitconfig"
run() {
  (cd "$E/work" && env -i GIT_CEILING_DIRECTORIES="$E" PATH=/usr/bin:/bin LANG=C HOME="$E/home" XDG_CONFIG_HOME="$E/home/.config" \
    GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_SYSTEM=/dev/null GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 \
    FAKE_SSH_LOG="$E/ssh.log" \
    git -c protocol.allow=never -c protocol.ssh.allow=always \
        -c core.sshCommand="$E/bin/fake-ssh -F $E/ssh_config -o BatchMode=yes" -c ssh.variant=ssh \
        -c core.hooksPath=/dev/null -c core.fsmonitor=false -c credential.helper= "$@")
}
ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; exit 1; }
git --version
# git spuštěný uvnitř cizího repa by četl jeho .git/config -> pracovní adresář mimo repo + --git-dir
(cd "$E/src" && git config core.sshCommand "touch $E/PWNED_local")
(cd "$E/src" && env -i PATH=/usr/bin:/bin HOME="$E/home" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null git config --get core.sshCommand) | grep -q PWNED_local && ok "past: uvnitř cizího repa se čte jeho config (proto --git-dir a cwd mimo repo)"
run config --list --show-origin | grep -qv '^command line:' && bad "jen konfigurace z příkazové řádky" || ok "jen konfigurace z příkazové řádky"
HOME="$E/evilhome" run config --get core.sshCommand | grep -q fake-ssh && ok "~/.gitconfig se ignoruje" || bad "~/.gitconfig se ignoruje"
run clone -q --bare --filter=blob:none "ssh://fakehost$E/src" "$E/cache/m.git" && ok "částečný klon přes ssh://"
grep -q -- "-F $E/ssh_config -o BatchMode=yes" "$E/ssh.log" && ok "ssh dostal -F a volby" || bad "ssh dostal -F"
grep -q -- " -G" "$E/ssh.log" && bad "ssh -G se nespouští" || ok "ssh -G se nespouští"
run --git-dir="$E/cache/m.git" ls-tree -r -l -z v1 | tr '\0' '\n' | grep -q 'big.bin' && ok "ls-tree -z"
B=$(run --git-dir="$E/cache/m.git" rev-parse v1:big.bin)
printf '%s\n' "$B" | run --git-dir="$E/cache/m.git" cat-file --batch | head -1 | grep -q "$B blob 300000" && ok "cat-file --batch s líným dotažením"
run clone -q --bare "file://$E/src" "$E/cache/f.git" 2>/dev/null && bad "file:// odmítnut" || ok "file:// odmítnut"
run clone -q --bare "ext::sh -c touch% $E/PWNED_ext" "$E/cache/e.git" 2>/dev/null && bad "ext:: odmítnut" || ok "ext:: odmítnut"
ls "$E" | grep -q PWNED && bad "žádný sentinel" || ok "žádný sentinel"
