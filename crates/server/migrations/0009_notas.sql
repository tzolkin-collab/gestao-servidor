-- O cofre na nuvem: as notas em Markdown do PC, sincronizadas nos dois sentidos
-- (sync/notes.py no app). Com elas aqui, o chat da nuvem e um agente fora do PC
-- leem e escrevem notas, e o PC recebe de volta.

CREATE TABLE notes (
    -- Caminho dentro do cofre, com "/", terminando em ".md". Comparação exata
    -- (binária): "Ata.md" e "ata.md" são notas diferentes aqui.
    path VARCHAR(500) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL PRIMARY KEY,
    -- O texto. Numa nota apagada fica o último texto, para dar para recuperar.
    body MEDIUMTEXT NOT NULL,
    -- SHA-256 do texto; vazio quando a nota está apagada. É o "estado" que cada
    -- aparelho manda como base ao gravar.
    hash VARCHAR(64) NOT NULL,
    deleted_at DATETIME(6) NULL,
    -- Número da gravação, crescente entre todas as notas: o cursor do pull.
    rev BIGINT NOT NULL,
    -- Aparelho que gravou; NULL quando foi a própria nuvem (o chat).
    device_id CHAR(36) NULL,
    author VARCHAR(40) NULL,
    updated_at DATETIME(6) NOT NULL,
    UNIQUE KEY ix_notes_rev (rev)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- O contador de `rev`. Toda gravação de nota trava esta linha primeiro, então as
-- gravações entram em fila e os números são confirmados na ordem.
CREATE TABLE note_revs (
    id TINYINT NOT NULL PRIMARY KEY,
    rev BIGINT NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

INSERT INTO note_revs (id, rev) VALUES (1, 0);
