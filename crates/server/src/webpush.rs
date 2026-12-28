//! Web Push: cifra o aviso para um navegador (RFC 8291, `aes128gcm`) e assina o
//! pedido ao serviço de push com a chave do servidor (VAPID, RFC 8292).
//!
//! Feito com as bibliotecas RustCrypto, sem OpenSSL: a imagem do servidor não tem.
//! Aqui não há banco nem rede; só bytes entrando e saindo.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use rand::rngs::OsRng;
use rand::RngCore;
use serde_json::json;
use sha2::Sha256;

/// Tamanho de registro anunciado no cabeçalho. O aviso inteiro cabe em um.
const RECORD_SIZE: u32 = 4096;
/// Os serviços de push aceitam até 4096 bytes no corpo; o texto fica bem abaixo.
pub const PAYLOAD_MAX: usize = 3000;

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(text.trim().trim_end_matches('='))
        .ok()
}

/// A chave do servidor: quem assina os pedidos. O navegador recebe a parte
/// pública ao se inscrever, e só aceita avisos assinados por ela.
pub struct Vapid {
    key: SigningKey,
}

impl Vapid {
    pub fn generate() -> Self {
        Self {
            key: SigningKey::random(&mut OsRng),
        }
    }

    pub fn from_bytes(private: &[u8]) -> Option<Self> {
        SigningKey::from_slice(private).ok().map(|key| Self { key })
    }

    pub fn private_bytes(&self) -> Vec<u8> {
        self.key.to_bytes().to_vec()
    }

    /// A chave pública, 65 bytes sem compressão, como o navegador espera.
    pub fn public_b64(&self) -> String {
        b64(self.key.verifying_key().to_encoded_point(false).as_bytes())
    }

    /// O cabeçalho Authorization para um serviço de push. `audience` é a origem
    /// do endpoint; `subject`, um contato do servidor (https ou mailto).
    pub fn authorization(&self, audience: &str, subject: &str, expires: i64) -> String {
        let header = b64(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = b64(json!({ "aud": audience, "exp": expires, "sub": subject })
            .to_string()
            .as_bytes());
        let signed = format!("{header}.{claims}");
        let signature: Signature = self.key.sign(signed.as_bytes());
        format!(
            "vapid t={signed}.{}, k={}",
            b64(&signature.to_bytes()),
            self.public_b64()
        )
    }
}

/// O que o navegador entrega ao se inscrever.
pub struct Target<'a> {
    /// Chave pública do navegador (`keys.p256dh`), em base64url.
    pub p256dh: &'a str,
    /// Segredo de autenticação (`keys.auth`), em base64url.
    pub auth: &'a str,
}

/// O corpo cifrado, pronto para o POST com `Content-Encoding: aes128gcm`.
pub fn encrypt(target: &Target, plain: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    encrypt_with(target, plain, &SecretKey::random(&mut OsRng), &salt)
}

fn encrypt_with(
    target: &Target,
    plain: &[u8],
    sender: &SecretKey,
    salt: &[u8; 16],
) -> Result<Vec<u8>, &'static str> {
    if plain.len() > PAYLOAD_MAX {
        return Err("Aviso grande demais.");
    }
    let receiver_bytes = unb64(target.p256dh).ok_or("Chave do navegador inválida.")?;
    let receiver =
        PublicKey::from_sec1_bytes(&receiver_bytes).map_err(|_| "Chave do navegador inválida.")?;
    let auth = unb64(target.auth).ok_or("Segredo do navegador inválido.")?;
    let sender_public = sender.public_key().to_encoded_point(false);
    let receiver_public = receiver.to_encoded_point(false);
    let shared = diffie_hellman(sender.to_nonzero_scalar(), receiver.as_affine());

    // RFC 8291, seção 3.4: o segredo combinado vira o material da chave, amarrado
    // às duas chaves públicas e ao segredo de autenticação.
    let mut info = b"WebPush: info\0".to_vec();
    info.extend_from_slice(receiver_public.as_bytes());
    info.extend_from_slice(sender_public.as_bytes());
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&auth), shared.raw_secret_bytes().as_slice())
        .expand(&info, &mut ikm)
        .map_err(|_| "Falha ao derivar a chave.")?;

    // RFC 8188: chave e nonce do conteúdo saem do sal.
    let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut key = [0u8; 16];
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut key)
        .and_then(|_| prk.expand(b"Content-Encoding: nonce\0", &mut nonce))
        .map_err(|_| "Falha ao derivar a chave.")?;

    // Um registro só: o texto e o byte 2, que marca o último registro.
    let mut record = plain.to_vec();
    record.push(2);
    let cipher = Aes128Gcm::new_from_slice(&key).map_err(|_| "Falha ao cifrar.")?;
    let sealed = cipher
        .encrypt(Nonce::from_slice(&nonce), record.as_slice())
        .map_err(|_| "Falha ao cifrar.")?;

    let mut body = Vec::with_capacity(86 + sealed.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(sender_public.as_bytes().len() as u8);
    body.extend_from_slice(sender_public.as_bytes());
    body.extend_from_slice(&sealed);
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;
    use p256::ecdsa::VerifyingKey;

    /// O exemplo do apêndice A da RFC 8291: com as mesmas chaves e o mesmo sal, o
    /// corpo cifrado tem de sair idêntico, byte a byte.
    #[test]
    fn exemplo_da_rfc_8291() {
        let sender =
            SecretKey::from_slice(&unb64("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap())
                .unwrap();
        let salt: [u8; 16] = unb64("DGv6ra1nlYgDCS1FRnbzlw").unwrap().try_into().unwrap();
        let target = Target {
            p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
            auth: "BTBZMqHH6r4Tts7J_aSIgg",
        };
        let body = encrypt_with(
            &target,
            b"When I grow up, I want to be a watermelon",
            &sender,
            &salt,
        )
        .unwrap();
        assert_eq!(
            b64(&body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn chave_do_navegador_errada_e_recusada() {
        let bad = Target {
            p256dh: "não é chave",
            auth: "BTBZMqHH6r4Tts7J_aSIgg",
        };
        assert!(encrypt(&bad, b"oi").is_err());
        let good = Target {
            p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
            auth: "BTBZMqHH6r4Tts7J_aSIgg",
        };
        assert!(encrypt(&good, &vec![b'x'; PAYLOAD_MAX + 1]).is_err());
        assert!(encrypt(&good, b"oi").is_ok());
    }

    #[test]
    fn assinatura_vapid_confere_com_a_chave_publica() {
        let vapid = Vapid::generate();
        let again = Vapid::from_bytes(&vapid.private_bytes()).unwrap();
        assert_eq!(vapid.public_b64(), again.public_b64());
        assert_eq!(unb64(&vapid.public_b64()).unwrap().len(), 65);

        let header = vapid.authorization("https://web.push.apple.com", "https://gestao.teste", 99);
        let token = header
            .strip_prefix("vapid t=")
            .and_then(|rest| rest.split(", k=").next())
            .unwrap();
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: serde_json::Value = serde_json::from_slice(&unb64(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        assert_eq!(claims["exp"], 99);
        let signature = Signature::from_slice(&unb64(parts[2]).unwrap()).unwrap();
        let public = VerifyingKey::from_sec1_bytes(&unb64(&vapid.public_b64()).unwrap()).unwrap();
        let signed = format!("{}.{}", parts[0], parts[1]);
        assert!(public.verify(signed.as_bytes(), &signature).is_ok());
    }
}
