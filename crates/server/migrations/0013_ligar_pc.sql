-- Ligar o PC pelo celular (wake.rs). A nuvem não alcança a rede de casa: ela
-- dispara uma rotina da Alexa pelo Voice Monkey, e a Echo manda o Wake-on-LAN.
CREATE TABLE pc_wake (
    id TINYINT NOT NULL PRIMARY KEY,
    -- O token do Voice Monkey, cifrado com SECRET_KEY (nonce + texto cifrado).
    sealed VARBINARY(1024) NOT NULL,
    -- Os 4 últimos caracteres, para a tela dizer qual token está lá.
    ending VARCHAR(8) NOT NULL,
    -- O id do gatilho de rotina no Voice Monkey.
    gatilho VARCHAR(100) NOT NULL,
    updated_by CHAR(36) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    -- O último pedido para ligar: segura o toque repetido.
    asked_at DATETIME(6) NULL,
    asked_by VARCHAR(100) NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
