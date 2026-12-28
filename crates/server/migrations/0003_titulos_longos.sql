-- O app não limita o tamanho do título; uma tarefa colada de uma conversa passa
-- de 255 letras e era recusada inteira.

ALTER TABLE projects MODIFY name VARCHAR(1000) NOT NULL DEFAULT '';
ALTER TABLE tasks MODIFY title VARCHAR(1000) NOT NULL DEFAULT '';
ALTER TABLE transactions MODIFY description VARCHAR(1000) NOT NULL DEFAULT '';
ALTER TABLE goals MODIFY name VARCHAR(1000) NOT NULL DEFAULT '';
ALTER TABLE contacts MODIFY name VARCHAR(1000) NOT NULL DEFAULT '';
ALTER TABLE meetings MODIFY title VARCHAR(1000) NOT NULL DEFAULT '';
