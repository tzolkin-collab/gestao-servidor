#!/bin/sh
# In English: IDIOMA=en ./instalar.sh <domain> <PC code>. The choice is kept for next time.
#
# Sobe o servidor do Tzolkin Gestão num Linux com Docker:
#
#     ./instalar.sh <domínio> <código do PC>
#
# O app do PC monta este comando para você, em Integrações > Configurar > Seu servidor na nuvem.
# O domínio já precisa apontar para este servidor, com as portas 80 e 443 livres.
# Pode ser repetido: atualiza o servidor e mantém as senhas e os dados. Para acrescentar outro
# PC, rode de novo com o código dele.
set -eu
cd "$(dirname "$0")"
umask 077
arquivo=.env

parar() { echo "$1" >&2; exit 1; }
guardado() { [ -f "$arquivo" ] && sed -n "s/^$1=//p" "$arquivo" | head -n 1 || true; }
sorteio() { od -An -N32 -tx1 /dev/urandom | tr -d ' \n'; }

idioma=${IDIOMA:-$(guardado IDIOMA)}
diga() { if [ "$idioma" = en ]; then echo "$2"; else echo "$1"; fi; }

dominio=${1:-$(guardado DOMINIO)}
codigo=${2:-}
[ -n "$dominio" ] || parar "$(diga "Uso: ./instalar.sh <domínio> <código do PC>" "Usage: IDIOMA=en ./instalar.sh <domain> <PC code>")"
echo "$dominio" | grep -Eq '^[A-Za-z0-9.-]+$' || parar "$(diga "O domínio não parece certo: $dominio" "The domain doesn't look right: $dominio")"
command -v docker >/dev/null 2>&1 || parar "$(diga "Falta o Docker: https://docs.docker.com/engine/install/" "Docker is missing: https://docs.docker.com/engine/install/")"
docker compose version >/dev/null 2>&1 || parar "$(diga "Falta o Docker Compose: https://docs.docker.com/compose/install/linux/" "Docker Compose is missing: https://docs.docker.com/compose/install/linux/")"
docker info >/dev/null 2>&1 || parar "$(diga "O Docker não respondeu. Entre como root ou use: sudo ./instalar.sh $*" "Docker didn't answer. Sign in as root or use: sudo IDIOMA=en ./instalar.sh $*")"

aparelhos=$(guardado APARELHOS)
if [ -n "$codigo" ]; then
    echo "$codigo" | grep -Eq '^[0-9a-f]{64}$' || parar "$(diga "O código do PC tem 64 letras e números. Copie o comando de novo." "The PC code has 64 letters and numbers. Copy the command again.")"
    case "$aparelhos" in
        *"$codigo"*) ;;
        "") aparelhos="PC=$codigo" ;;
        *) aparelhos="$aparelhos;PC $(echo "$codigo" | cut -c1-4)=$codigo" ;;
    esac
fi
[ -n "$aparelhos" ] || parar "$(diga "Falta o código do PC. Copie o comando inteiro que o app mostra." "The PC code is missing. Copy the whole command the app shows.")"

senha=$(guardado SENHA_BANCO); [ -n "$senha" ] || senha=$(sorteio)
chave=$(guardado CHAVE_SECRETA); [ -n "$chave" ] || chave=$(sorteio)
imagem=${IMAGEM:-$(guardado IMAGEM)}
{
    diga "# Criado pelo instalar.sh. Guarde uma cópia: sem estas senhas o banco não abre." "# Created by instalar.sh. Keep a copy: without these passwords the database won't open."
    echo "DOMINIO=$dominio"
    echo "APARELHOS=$aparelhos"
    echo "SENHA_BANCO=$senha"
    echo "CHAVE_SECRETA=$chave"
    if [ -n "$imagem" ]; then echo "IMAGEM=$imagem"; fi
    if [ "$idioma" = en ]; then echo "IDIOMA=en"; fi
} > "$arquivo.novo"
mv "$arquivo.novo" "$arquivo"

diga "Subindo o servidor. Na primeira vez leva alguns minutos." "Starting the server. The first time takes a few minutes."
docker compose pull --quiet --ignore-pull-failures || true
docker compose up -d --remove-orphans

diga "Esperando https://$dominio responder" "Waiting for https://$dominio to answer"
opcao=""
[ "$dominio" = "localhost" ] && opcao="--insecure"
tentativa=0
while [ "$tentativa" -lt 60 ]; do
    if curl -fsS $opcao --max-time 5 "https://$dominio/health" 2>/dev/null | grep -q '"ok":true'; then
        echo
        diga "Pronto: https://$dominio" "Ready: https://$dominio"
        diga "Volte ao app do PC e toque em Testar e ligar." "Go back to the PC app and press Test and connect."
        exit 0
    fi
    tentativa=$((tentativa + 1))
    sleep 3
done
diga "O servidor subiu, mas https://$dominio ainda não respondeu. Confira:" "The server started, but https://$dominio hasn't answered yet. Check that:" >&2
diga "  1. o domínio aponta para o IP deste servidor;" "  1. the domain points to this server's IP;" >&2
diga "  2. as portas 80 e 443 estão abertas e livres;" "  2. ports 80 and 443 are open and free;" >&2
diga "  3. os avisos em: docker compose logs --tail 40" "  3. there are no errors in: docker compose logs --tail 40" >&2
exit 1
