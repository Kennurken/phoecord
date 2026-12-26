//! The signing key: one per user, made on first use and kept, because Android takes an APK as an
//! update only if it is signed with the key of the copy it replaces.
//!
//! Its bytes are a keystore in the format of Java's `keytool`, PKCS#12, which made these keys
//! before 5.4.4, so that Android's own tools can still use them. Where they are kept is for others:
//! a file (`keyfile.rs`) or the browser's storage. A keystore can go from one to the other.
//!
//! No error and no message holds anything of the key.

use anyhow::{Context, anyhow, bail, ensure};
use p12_keystore::{Certificate, KeyStore, KeyStoreEntry, Pkcs12ImportPolicy, PrivateKeyChain};
use ring::rand::SystemRandom;
use ring::signature::{self, EcdsaKeyPair, RsaKeyPair, UnparsedPublicKey, VerificationAlgorithm};
use x509_parser::prelude::{FromDer, X509Certificate};

pub(crate) const ALIAS: &str = "phoecord";
/// A local, throwaway password for a key that exists only to let one person sideload their own
/// patched copy of their own app; it protects nothing a stranger could use against them.
pub(crate) const PASSWORD: &str = "phoecord-android-trial";

/// A keystore with one key is about 2 KB.
pub(crate) const MAX_KEYSTORE: u64 = 1 << 20;

/// A new key, as the bytes of a keystore.
pub fn new_keystore() -> anyhow::Result<Vec<u8>> {
    // P-256: every Android since 7 takes it in a v2 signature. Until 5.4.4 it was RSA.
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let mut params = rcgen::CertificateParams::default();
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "PhoeCord Android");
    let certificate = params.self_signed(&key)?;

    let chain = PrivateKeyChain::new(
        vec![1],
        p12_keystore::PrivateKey::from_der(key.serialized_der())?,
        [Certificate::from_der(certificate.der())?],
    );
    let mut store = KeyStore::new();
    store.add_entry(ALIAS, KeyStoreEntry::PrivateKeyChain(chain));
    Ok(store.writer(PASSWORD).write()?)
}

/// A key and its certificate that we sign with ourselves.
pub struct Pair {
    secret: Secret,
    certificate: Vec<u8>,
    /// The certificate's `SubjectPublicKeyInfo`, as Android compares it.
    public_key: Vec<u8>,
}

enum Secret {
    Rsa(RsaKeyPair),
    P256(EcdsaKeyPair),
}

impl Pair {
    /// The key in a keystore; `None` for a kind of key we have no way to sign with.
    pub fn from_keystore(bytes: &[u8]) -> anyhow::Result<Option<Self>> {
        let store = KeyStore::from_pkcs12(bytes, PASSWORD, Pkcs12ImportPolicy::Strict)
            .map_err(|err| anyhow!("can't be read ({err}); no other key was made"))?;
        let chain = store
            .entries()
            .find_map(|(alias, entry)| match entry {
                KeyStoreEntry::PrivateKeyChain(chain) if alias.eq_ignore_ascii_case(ALIAS) => {
                    Some(chain)
                }
                _ => None,
            })
            .with_context(|| format!("holds no key named {ALIAS:?}"))?;
        let certificate = chain.certs().first().context("holds no certificate")?;
        Self::new(chain.key().as_der(), certificate.as_der())
    }

    /// `None` for a kind of key we have no way to sign with.
    fn new(pkcs8: &[u8], certificate: &[u8]) -> anyhow::Result<Option<Self>> {
        let rng = SystemRandom::new();
        let algorithm = &signature::ECDSA_P256_SHA256_ASN1_SIGNING;
        let secret = if let Ok(pair) = RsaKeyPair::from_pkcs8(pkcs8) {
            Secret::Rsa(pair)
        } else if let Ok(pair) = EcdsaKeyPair::from_pkcs8(algorithm, pkcs8, &rng) {
            Secret::P256(pair)
        } else {
            return Ok(None);
        };

        let Ok((_, parsed)) = X509Certificate::from_der(certificate) else {
            bail!("its certificate can't be read");
        };
        let subject = parsed.public_key();
        let pair = Self {
            public_key: subject.raw.to_vec(),
            certificate: certificate.to_vec(),
            secret,
        };
        let verifier: &dyn VerificationAlgorithm = match pair.secret {
            Secret::Rsa(_) => &signature::RSA_PKCS1_2048_8192_SHA256,
            Secret::P256(_) => &signature::ECDSA_P256_SHA256_ASN1,
        };
        let sample = b"PhoeCord";
        ensure!(
            UnparsedPublicKey::new(verifier, &subject.subject_public_key.data)
                .verify(sample, &pair.sign(sample)?)
                .is_ok(),
            "its certificate belongs to another key"
        );
        Ok(Some(pair))
    }

    /// The number the scheme gives this kind of signature, both with SHA-256.
    pub fn algorithm_id(&self) -> u32 {
        match self.secret {
            Secret::Rsa(_) => 0x0103,
            Secret::P256(_) => 0x0201,
        }
    }

    pub fn certificate(&self) -> &[u8] {
        &self.certificate
    }

    pub fn public_key(&self) -> &[u8] {
        &self.public_key
    }

    pub fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        let rng = SystemRandom::new();
        match &self.secret {
            Secret::Rsa(pair) => {
                let mut signature = vec![0; pair.public().modulus_len()];
                pair.sign(&signature::RSA_PKCS1_SHA256, &rng, message, &mut signature)
                    .map(|()| signature)
            }
            Secret::P256(pair) => pair
                .sign(&rng, message)
                .map(|signature| signature.as_ref().to_vec()),
        }
        .map_err(|_| anyhow!("the signature could not be made"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_of_another_key_is_refused() {
        let [one, other] =
            [(); 2].map(|()| rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap());
        let certificate = rcgen::CertificateParams::default()
            .self_signed(&other)
            .unwrap();
        let error = Pair::new(one.serialized_der(), certificate.der()).err();
        assert!(error.unwrap().to_string().contains("another key"));
        assert!(Pair::new(b"no key", certificate.der()).unwrap().is_none());
    }
}
