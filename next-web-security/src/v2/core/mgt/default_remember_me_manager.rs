use std::{any::Any, sync::Arc};

use crate::core::{
    authc::{
        authentication_info::AuthenticationInfo, authentication_token::AuthenticationToken,
        remember_me_authentication_token::RememberMeAuthenticationToken,
        username_password_token::UsernamePasswordToken,
    },
    crypto::{
        cipher::{aes_cipher_service::AesCipherService, cipher_service::CipherService},
        crypto_error::CryptoError,
    },
    subject::{
        Subject, principal_collection::PrincipalCollection,
        simple_principal_collection::SimplePrincipalCollection, subject_context::SubjectContext,
    },
    util::object::Object,
};
#[cfg(feature = "web")]
use crate::web::subject::web_subject::WebSubject;
use next_web_core::error::BoxError;
#[cfg(feature = "web")]
use next_web_core::http::HttpResponse;

#[derive(Clone)]
pub struct DefaultRememberMeManager<C = AesCipherService> {
    serializer: DefaultSerializer,
    cipher_service: C,
    /// Cipher encryption key to use with the Cipher when encrypting data
    encryption_cipher_key: Vec<u8>,
    /// Cipher decryption key to use with the Cipher when decrypting data
    decryption_cipher_key: Vec<u8>,
}

impl DefaultRememberMeManager {
    pub fn with_key(key: Vec<u8>) -> Self {
        let mut manager = Self::default();
        manager.set_cipher_key(key);
        manager
    }
}

impl<C> DefaultRememberMeManager<C>
where
    C: CipherService,
{
    pub fn new(cipher_service: C, key: Vec<u8>) -> Self {
        Self {
            cipher_service,
            serializer: Default::default(),
            encryption_cipher_key: key.clone(),
            decryption_cipher_key: key,
        }
    }

    pub fn get_serializer(&self) -> &DefaultSerializer {
        &self.serializer
    }

    pub fn get_cipher_service(&self) -> &C {
        &self.cipher_service
    }

    pub fn set_cipher_service(&mut self, cipher_service: C) {
        self.cipher_service = cipher_service;
    }

    pub fn get_encryption_cipher_key(&self) -> &[u8] {
        &self.encryption_cipher_key
    }

    pub fn set_encryption_cipher_key(&mut self, key: Vec<u8>) {
        self.encryption_cipher_key = key;
    }

    pub fn get_decryption_cipher_key(&self) -> &[u8] {
        &self.decryption_cipher_key
    }

    pub fn set_decryption_cipher_key(&mut self, key: Vec<u8>) {
        self.decryption_cipher_key = key;
    }

    pub fn get_cipher_key(&self) -> &[u8] {
        self.get_encryption_cipher_key()
    }

    pub fn set_cipher_key(&mut self, key: Vec<u8>) {
        self.set_encryption_cipher_key(key.clone());
        self.set_decryption_cipher_key(key);
    }

    // 核心方法实现
    pub fn is_remember_me(&self, token: &dyn AuthenticationToken) -> bool {
        if let Some(token) = (token as &dyn Any).downcast_ref::<UsernamePasswordToken>() {
            return token.is_remember_me();
        }
        false
    }

    fn get_identity_to_remember<'a>(
        &'a self,
        _subject: &dyn Subject,
        info: &'a dyn AuthenticationInfo,
    ) -> Option<&'a Arc<dyn PrincipalCollection>> {
        info.get_principals()
    }

    fn _remember_identity(
        &self,
        #[cfg(feature = "web")] subject: &dyn WebSubject,
        #[cfg(not(feature = "web"))] subject: &dyn Subject,
        principals: &dyn PrincipalCollection,
        ext: &dyn DefaultRememberMeManagerExt,

        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) -> Result<(), BoxError> {
        let bytes = self.convert_principals_to_bytes(principals)?;
        #[cfg(feature = "web")]
        ext.remember_serialized_identity(subject, &bytes, resp)?;
        #[cfg(not(feature = "web"))]
        ext.remember_serialized_identity(subject, &bytes)?;
        Ok(())
    }

    pub(super) fn convert_principals_to_bytes(
        &self,
        principals: &dyn PrincipalCollection,
    ) -> Result<Vec<u8>, BoxError> {
        let bytes = self.serialize(principals)?;
        // 检查是否启用加密
        Ok(self.encrypt(&bytes).map_err(Into::<BoxError>::into)?)
    }

    pub fn convert_bytes_to_principals(
        &self,
        bytes: &[u8],
        _subject_context: &dyn SubjectContext,
    ) -> Result<Arc<dyn PrincipalCollection>, BoxError> {
        let bytes = self.decrypt(bytes)?;
        self.deserialize(&bytes)
    }

    fn encrypt(&self, serialized: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.cipher_service
            .encrypt(serialized, &self.encryption_cipher_key)
    }

    fn decrypt(&self, encrypted: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.cipher_service
            .decrypt(encrypted, &self.decryption_cipher_key)
    }

    fn serialize(&self, principals: &dyn PrincipalCollection) -> Result<Vec<u8>, BoxError> {
        self.serializer.serialize(principals)
    }

    fn deserialize(
        &self,
        serialized_identity: &[u8],
    ) -> Result<Arc<dyn PrincipalCollection>, BoxError> {
        self.serializer.deserialize(serialized_identity)
    }
}

#[cfg(feature = "web")]
impl<C> DefaultRememberMeManager<C>
where
    C: CipherService,
{
    pub fn remember_identity(
        &self,
        subject: &dyn WebSubject,
        _token: &dyn AuthenticationToken,
        authc_info: &dyn AuthenticationInfo,
        ext: &dyn DefaultRememberMeManagerExt,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), BoxError> {
        if let Some(principals) = self.get_identity_to_remember(subject, authc_info) {
            self._remember_identity(subject, principals.as_ref(), ext, resp)?;
        }

        Ok(())
    }
}

#[cfg(not(feature = "web"))]
impl<C> DefaultRememberMeManager<C>
where
    C: CipherService,
{
    pub fn remember_identity(
        &self,
        subject: &dyn Subject,
        _token: &dyn AuthenticationToken,
        authc_info: &dyn AuthenticationInfo,
        ext: &dyn DefaultRememberMeManagerExt,
    ) -> Result<(), BoxError> {
        if let Some(principals) = self.get_identity_to_remember(subject, authc_info) {
            self._remember_identity(subject, principals.as_ref(), ext)?;
        }

        Ok(())
    }
}

impl Default for DefaultRememberMeManager {
    fn default() -> Self {
        let cipher_service = AesCipherService::default();
        // If the operating system cannot provide randomness, the empty key makes
        // remember-me operations fail closed instead of falling back to plaintext.
        let key = cipher_service.generate_new_key().unwrap_or_default();

        Self {
            serializer: Default::default(),
            cipher_service,
            encryption_cipher_key: key.clone(),
            decryption_cipher_key: key,
        }
    }
}

/// A versioned portable serializer preserving each realm and its principals.
/// Principals are restored as strings; custom collections must explicitly
/// provide a portable representation to enable remember-me persistence.
#[derive(Clone, Default)]
pub struct DefaultSerializer;

impl DefaultSerializer {
    /// Returns the bytes a remember-me cookie carries for the given principals.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals to remember.
    ///
    /// # Errors
    ///
    /// Returns an error when the principals do not fit the format.
    pub fn serialize(&self, principals: &dyn PrincipalCollection) -> Result<Vec<u8>, BoxError> {
        let values = principals.persistent_values()
            .ok_or("The principal collection has no portable representation")?;
        if values.iter().all(|(_, principals)| principals.is_empty()) {
            return Err("The remembered identity holds no principal".into());
        }
        Ok(serde_json::to_vec(&(1_u8, values))?)
    }

    /// Returns the principals a remember-me cookie carries, from its bytes.
    ///
    /// # Arguments
    ///
    /// * `bytes` - The bytes of the cookie.
    ///
    /// # Errors
    ///
    /// Returns an error when the bytes are not the format
    /// [`Self::serialize`] writes.
    pub fn deserialize(&self, bytes: &[u8]) -> Result<Arc<dyn PrincipalCollection>, BoxError> {
        let (version, values): (u8, Vec<(String, Vec<String>)>) = serde_json::from_slice(bytes)?;
        if version != 1 { return Err("Unsupported remembered identity version".into()); }
        let mut principals = SimplePrincipalCollection::default();
        for (realm, values) in values {
            for value in values { principals.add(Object::Str(value), realm.clone()); }
        }
        if principals.is_empty() { return Err("The remembered identity holds no principal".into()); }
        Ok(Arc::new(principals))
    }
}

#[cfg(test)]
mod tests {

    use super::DefaultSerializer;
    use crate::core::{
        subject::simple_principal_collection::SimplePrincipalCollection, util::object::Object,
    };

    #[test]
    fn a_remembered_identity_survives_the_round_trip() {
        let principals =
            SimplePrincipalCollection::new([Object::Str("root".to_string())], "iniRealm");
        let serializer = DefaultSerializer;

        let bytes = serializer
            .serialize(&principals)
            .expect("the identity serializes");
        let remembered = serializer
            .deserialize(&bytes)
            .expect("the identity deserializes");

        assert_eq!(
            remembered.get_primary_principal().map(ToString::to_string),
            Some("root".to_string())
        );
        assert_eq!(
            remembered
                .get_realm_names()
                .map(|names| names.into_iter().collect::<Vec<_>>()),
            Some(vec!["iniRealm"])
        );
    }

    #[test]
    fn a_truncated_identity_is_refused() {
        let serializer = DefaultSerializer;
        let principals =
            SimplePrincipalCollection::new([Object::Str("root".to_string())], "iniRealm");
        let bytes = serializer
            .serialize(&principals)
            .expect("the identity serializes");

        let error = serializer
            .deserialize(&bytes[..bytes.len() - 1])
            .err()
            .expect("the identity is incomplete");

        assert!(!error.to_string().is_empty());
    }

    #[test]
    fn bytes_that_are_not_the_format_are_refused() {
        let serializer = DefaultSerializer;

        assert!(serializer.deserialize(&[0x00]).is_err());
        assert!(serializer.deserialize(&[0, 0, 0, 0]).is_err());
    }
}

pub trait DefaultRememberMeManagerExt
where
    Self: Send + Sync,
{
    fn remember_serialized_identity(
        &self,
        #[cfg(feature = "web")] subject: &dyn WebSubject,
        #[cfg(not(feature = "web"))] subject: &dyn Subject,
        serialized: &[u8],

        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) -> Result<(), BoxError>;
}
