-- Colunas que o app ganhou depois da primeira versão: subitens (parent_id),
-- hora da tarefa, vários projetos por contato e os dados do Meet.

ALTER TABLE projects ADD COLUMN parent_id CHAR(36) NULL, ADD KEY ix_projects_parent (parent_id);

ALTER TABLE tasks
    ADD COLUMN due_time VARCHAR(255) NULL,
    ADD COLUMN parent_id CHAR(36) NULL,
    ADD KEY ix_tasks_parent (parent_id);

ALTER TABLE transactions ADD COLUMN icon TEXT NULL;

ALTER TABLE contacts
    ADD COLUMN parent_id CHAR(36) NULL,
    ADD COLUMN project_ids JSON NULL,
    ADD COLUMN google_seen JSON NULL,
    ADD KEY ix_contacts_parent (parent_id);

ALTER TABLE meetings
    ADD COLUMN call_id VARCHAR(80) NULL,
    ADD COLUMN people JSON NULL,
    ADD COLUMN recording_url TEXT NULL,
    ADD COLUMN transcript_url TEXT NULL;
