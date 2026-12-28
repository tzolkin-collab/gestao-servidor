#!/bin/sh
# Copia o banco para um arquivo, sem parar o servidor:  ./copia.sh
# Para voltar:  gunzip -c copias/ARQUIVO | docker compose exec -T banco sh -c 'mysql -ugestao -p"$MYSQL_PASSWORD" gestao'
set -eu
cd "$(dirname "$0")"
umask 077
mkdir -p copias
destino="copias/gestao-$(date +%Y%m%d-%H%M%S).sql"
docker compose exec -T banco sh -c \
    'mysqldump --single-transaction --no-tablespaces -ugestao -p"$MYSQL_PASSWORD" gestao' > "$destino"
gzip "$destino"
echo "Cópia em $destino.gz"
