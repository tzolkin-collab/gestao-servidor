#!/bin/sh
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

dominio=${1:-$(guardado DOMINIO)}
codigo=${2:-}
[ -n "$dominio" ] || parar "Uso: ./instalar.sh <domínio> <código do PC>"
echo "$dominio" | grep -Eq '^[A-Za-z0-9.-]+$' || parar "O domínio não parece certo: $dominio"
command -v docker >/dev/null 2>&1 || parar "Falta o Docker: https://docs.docker.com/engine/install/"
docker compose version >/dev/null 2>&1 || parar "Falta o Docker Compose: https://docs.docker.com/compose/install/linux/"
docker info >/dev/null 2>&1 || parar "O Docker não respondeu. Entre como root ou use: sudo ./instalar.sh $*"

aparelhos=$(guardado APARELHOS)
if [ -n "$codigo" ]; then
    echo "$codigo" | grep -Eq '^[0-9a-f]{64}$' || parar "O código do PC tem 64 letras e números. Copie o comando de novo."
    case "$aparelhos" in
        *"$codigo"*) ;;
        "") aparelhos="PC=$codigo" ;;
        *) aparelhos="$aparelhos;PC $(echo "$codigo" | cut -c1-4)=$codigo" ;;
    esac
fi
[ -n "$aparelhos" ] || parar "Falta o código do PC. Copie o comando inteiro que o app mostra."

senha=$(guardado SENHA_BANCO); [ -n "$senha" ] || senha=$(sorteio)
chave=$(guardado CHAVE_SECRETA); [ -n "$chave" ] || chave=$(sorteio)
imagem=${IMAGEM:-$(guardado IMAGEM)}
{
    echo "# Criado pelo instalar.sh. Guarde uma cópia: sem estas senhas o banco não abre."
    echo "DOMINIO=$dominio"
    echo "APARELHOS=$aparelhos"
    echo "SENHA_BANCO=$senha"
    echo "CHAVE_SECRETA=$chave"
    if [ -n "$imagem" ]; then echo "IMAGEM=$imagem"; fi
} > "$arquivo.novo"
mv "$arquivo.novo" "$arquivo"

echo "Subindo o servidor. Na primeira vez leva alguns minutos."
docker compose pull --quiet --ignore-pull-failures || true
docker compose up -d --remove-orphans

echo "Esperando https://$dominio responder"
opcao=""
[ "$dominio" = "localhost" ] && opcao="--insecure"
tentativa=0
while [ "$tentativa" -lt 60 ]; do
    if curl -fsS $opcao --max-time 5 "https://$dominio/health" 2>/dev/null | grep -q '"ok":true'; then
        echo
        echo "Pronto: https://$dominio"
        echo "Volte ao app do PC e toque em Testar e ligar."
        exit 0
    fi
    tentativa=$((tentativa + 1))
    sleep 3
done
echo "O servidor subiu, mas https://$dominio ainda não respondeu. Confira:" >&2
echo "  1. o domínio aponta para o IP deste servidor;" >&2
echo "  2. as portas 80 e 443 estão abertas e livres;" >&2
echo "  3. os avisos em: docker compose logs --tail 40" >&2
exit 1
