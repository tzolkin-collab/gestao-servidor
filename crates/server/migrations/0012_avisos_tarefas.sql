-- Avisos de tarefa (push.rs): antes do prazo, quando atrasa, as que vencem hoje
-- e as que atrasaram ontem. Ligados por padrão, com 60 minutos de antecedência.
ALTER TABLE push_settings
    ADD COLUMN tasks BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN task_lead SMALLINT UNSIGNED NOT NULL DEFAULT 60;
