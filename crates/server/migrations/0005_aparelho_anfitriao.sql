-- O PC é o aparelho que atende os pedidos do relé (chat com as IAs, notas).
-- Só quem nasce da variável DEVICES do servidor pode ser anfitrião: um
-- aparelho pareado por código nunca recebe os pedidos dos outros.
ALTER TABLE devices ADD COLUMN host TINYINT(1) NOT NULL DEFAULT 0;
