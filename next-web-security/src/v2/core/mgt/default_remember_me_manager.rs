//! Shiro's `DefaultRememberMeManager`: the cipher, the serializer and the keys
//! that turn the principals of a subject into the value a transport carries.
//!
//! The manager has no transport of its own. A type that implements
//! [`DefaultRememberMeManagerExt`] stores the bytes it produces, and the cookie
//! manager of the web tree is that type. The value is serialized first and then
//! encrypted with AES, so a client cannot read or forge the identity it carries.

use std::{
    any::Any,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use tracing::warn;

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
};
#[cfg(feature = "web")]
use crate::web::subject::web_subject::WebSubject;
#[cfg(feature = "web")]
use next_web_core::http::HttpResponse;
use next_web_core::{any::AnyValue, error::BoxError};

/// The manager that encrypts a remembered identity with a [`CipherService`].
///
/// One key encrypts on the way out and one decrypts on the way in. They are the
/// same key unless the caller sets them apart with
/// [`DefaultRememberMeManager::set_encryption_cipher_key`] and
/// [`DefaultRememberMeManager::set_decryption_cipher_key`], which is what lets a
/// key be rotated for new logins before the old one stops being accepted.
///
/// The serializer is fixed to the format of [`DefaultSerializer`]: principals
/// travel as strings per realm, so a custom principal type does not survive a
/// round trip.
///
/// A manager that is built without a key mints one for the process, which is what
/// keeps a default deployment from writing readable identities. Such a key is
/// worth nothing the moment the process ends: every restart invalidates the
/// cookies of the clients that were remembered, and a second replica cannot open
/// a cookie the first one wrote. The manager says so once, the first time it
/// seals an identity, and
/// [`DefaultRememberMeManager::is_encryption_key_process_local`] lets a deployment
/// check the same thing before it starts serving.
#[derive(Clone)]
pub struct DefaultRememberMeManager<C = AesCipherService> {
    serializer: DefaultSerializer,
    cipher_service: C,
    /// Cipher encryption key to use with the Cipher when encrypting data
    encryption_cipher_key: Vec<u8>,
    /// Cipher decryption key to use with the Cipher when decrypting data
    decryption_cipher_key: Vec<u8>,
    /// Whether the encryption key was minted for this process rather than
    /// configured.
    encryption_key_is_process_local: bool,
    /// Whether the operator was already told that the key is process-local.
    warned_about_process_local_key: Arc<AtomicBool>,
}

impl DefaultRememberMeManager {
    /// Creates a manager with AES and the given key, used in both directions.
    ///
    /// # Arguments
    ///
    /// * `key` - The key that encrypts and decrypts the remembered identity.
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
    /// Creates a manager with the given cipher and key, used in both directions.
    ///
    /// # Arguments
    ///
    /// * `cipher_service` - The cipher that encrypts and decrypts the value.
    /// * `key` - The key that encrypts and decrypts the remembered identity.
    pub fn new(cipher_service: C, key: Vec<u8>) -> Self {
        Self {
            cipher_service,
            serializer: Default::default(),
            encryption_cipher_key: key.clone(),
            decryption_cipher_key: key,
            encryption_key_is_process_local: false,
            warned_about_process_local_key: Arc::new(AtomicBool::new(true)),
        }
    }

    /// Returns the serializer of the manager.
    pub fn get_serializer(&self) -> &DefaultSerializer {
        &self.serializer
    }

    /// Returns the cipher of the manager.
    pub fn get_cipher_service(&self) -> &C {
        &self.cipher_service
    }

    /// Sets the cipher of the manager.
    ///
    /// The cipher must accept the length of the keys the manager holds, or every
    /// remember-me operation fails with a [`CryptoError`].
    ///
    /// # Arguments
    ///
    /// * `cipher_service` - The cipher that encrypts and decrypts the value.
    pub fn set_cipher_service(&mut self, cipher_service: C) {
        self.cipher_service = cipher_service;
    }

    /// Returns the key that encrypts a remembered identity.
    pub fn get_encryption_cipher_key(&self) -> &[u8] {
        &self.encryption_cipher_key
    }

    /// Sets the key that encrypts a remembered identity.
    ///
    /// New logins are encrypted with the new key; a value encrypted with the old
    /// one still decodes as long as the decryption key is unchanged. The key the
    /// caller sets is configuration, so it is shared by every replica and kept
    /// across restarts, and the manager no longer reports its key as process-local.
    ///
    /// # Arguments
    ///
    /// * `key` - The key that encrypts.
    pub fn set_encryption_cipher_key(&mut self, key: Vec<u8>) {
        self.encryption_cipher_key = key;
        self.encryption_key_is_process_local = false;
    }

    /// Returns whether the key that encrypts a remembered identity was minted for
    /// this process.
    ///
    /// A manager built with [`DefaultRememberMeManager::default`] mints its key,
    /// which makes every remember-me cookie useless once the process restarts and
    /// unreadable to another replica. A deployment that serves more than one
    /// process, or that restarts, sets a key with
    /// [`DefaultRememberMeManager::set_cipher_key`] and checks this answer at
    /// startup.
    pub fn is_encryption_key_process_local(&self) -> bool {
        self.encryption_key_is_process_local
    }

    /// Returns the key that decrypts a remembered identity.
    pub fn get_decryption_cipher_key(&self) -> &[u8] {
        &self.decryption_cipher_key
    }

    /// Sets the key that decrypts a remembered identity.
    ///
    /// A value encrypted with another key is refused rather than accepted, so a
    /// key that is dropped from this slot stops working at once.
    ///
    /// # Arguments
    ///
    /// * `key` - The key that decrypts.
    pub fn set_decryption_cipher_key(&mut self, key: Vec<u8>) {
        self.decryption_cipher_key = key;
    }

    /// Returns the key that encrypts a remembered identity, which is the key a
    /// caller that configured one key reads back.
    pub fn get_cipher_key(&self) -> &[u8] {
        self.get_encryption_cipher_key()
    }

    /// Sets one key for both directions.
    ///
    /// # Arguments
    ///
    /// * `key` - The key that encrypts and decrypts.
    pub fn set_cipher_key(&mut self, key: Vec<u8>) {
        self.set_encryption_cipher_key(key.clone());
        self.set_decryption_cipher_key(key);
    }

    /// Returns whether the token asked to be remembered.
    ///
    /// Only a [`UsernamePasswordToken`] carries the choice; every other token
    /// answers `false`, so a token that is itself a remembered identity is not
    /// treated as a request to remember.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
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

    /// Returns the encrypted bytes of the principals, which is the value a
    /// transport stores.
    ///
    /// # Arguments
    ///
    /// * `principals` - The identity to carry.
    ///
    /// # Errors
    ///
    /// Returns an error when the principals have no portable representation, and
    /// when the cipher refuses the key.
    pub(super) fn convert_principals_to_bytes(
        &self,
        principals: &dyn PrincipalCollection,
    ) -> Result<Vec<u8>, BoxError> {
        self.warn_about_process_local_key();

        let bytes = self.serialize(principals)?;
        // The cipher runs unconditionally: a manager always encrypts, so an
        // empty key fails here instead of writing a readable identity.
        Ok(self.encrypt(&bytes).map_err(Into::<BoxError>::into)?)
    }

    /// Tells the operator that the key of the manager lives only as long as the
    /// process, once.
    ///
    /// The warning belongs to the moment an identity is sealed rather than to the
    /// construction of the manager: an application that never remembers a client
    /// has nothing to be told about, and a key that is configured before the first
    /// login is never reported at all.
    fn warn_about_process_local_key(&self) {
        if !self.encryption_key_is_process_local {
            return;
        }

        if self
            .warned_about_process_local_key
            .swap(true, Ordering::SeqCst)
        {
            return;
        }

        warn!(
            "Remember-me is sealing identities with a key that was generated for this process. \
             A restart invalidates every remember-me cookie, and a second replica cannot open a \
             cookie the first one wrote; set a key with `set_cipher_key` (or build the manager \
             with `CookieRememberMeManager::new`) and keep it in configuration."
        );
    }

    /// Returns the principals a stored value carries.
    ///
    /// # Arguments
    ///
    /// * `bytes` - The encrypted value of an earlier login.
    /// * `_subject_context` - The context of the call. It is kept for the shape
    ///   of Shiro's API; this manager does not consult it.
    ///
    /// # Errors
    ///
    /// Returns an error when the value does not decrypt with the configured key,
    /// and when it does not deserialize into the format of
    /// [`DefaultSerializer`].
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
    /// Remembers the principals of the authentication, through the transport the
    /// caller passes in.
    ///
    /// An authentication that names no principals stores nothing, so a login of
    /// an account without an identity leaves the old value in place.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject the login produced.
    /// * `_token` - What the user presented; the manager decides whether to
    ///   remember from the authentication rather than from the token.
    /// * `authc_info` - The authentication of the account.
    /// * `ext` - The transport that stores the value.
    /// * `resp` - The response the identity is written to.
    ///
    /// # Errors
    ///
    /// Returns an error when the identity cannot be serialized, encrypted or
    /// stored.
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
    /// Remembers the principals of the authentication, through the transport the
    /// caller passes in.
    ///
    /// An authentication that names no principals stores nothing, so a login of
    /// an account without an identity leaves the old value in place.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject the login produced.
    /// * `_token` - What the user presented; the manager decides whether to
    ///   remember from the authentication rather than from the token.
    /// * `authc_info` - The authentication of the account.
    /// * `ext` - The transport that stores the value.
    ///
    /// # Errors
    ///
    /// Returns an error when the identity cannot be serialized, encrypted or
    /// stored.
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
        let key_is_process_local = !key.is_empty();

        Self {
            serializer: Default::default(),
            cipher_service,
            encryption_cipher_key: key.clone(),
            decryption_cipher_key: key,
            encryption_key_is_process_local: key_is_process_local,
            warned_about_process_local_key: Arc::new(AtomicBool::new(false)),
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
        let values = principals
            .persistent_values()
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
        if version != 1 {
            return Err("Unsupported remembered identity version".into());
        }
        let mut principals = SimplePrincipalCollection::default();
        for (realm, values) in values {
            for value in values {
                principals.add(AnyValue::String(value), realm.clone());
            }
        }
        if principals.is_empty() {
            return Err("The remembered identity holds no principal".into());
        }
        Ok(Arc::new(principals))
    }
}

#[cfg(test)]
mod tests {

    use next_web_core::any::AnyValue;

    use super::DefaultSerializer;
    use crate::core::subject::simple_principal_collection::SimplePrincipalCollection;

    #[test]
    fn a_remembered_identity_survives_the_round_trip() {
        let principals =
            SimplePrincipalCollection::new([AnyValue::String("root".to_string())], "iniRealm");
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
            SimplePrincipalCollection::new([AnyValue::String("root".to_string())], "iniRealm");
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

    #[test]
    fn a_manager_without_a_configured_key_says_so() {
        use super::DefaultRememberMeManager;

        let manager = DefaultRememberMeManager::default();

        assert!(
            manager.is_encryption_key_process_local(),
            "a manager built without a key mints one for this process"
        );
    }

    #[test]
    fn a_manager_with_a_configured_key_is_not_process_local() {
        use super::DefaultRememberMeManager;

        let manager = DefaultRememberMeManager::with_key(vec![0u8; 16]);

        assert!(!manager.is_encryption_key_process_local());
    }

    #[test]
    fn setting_a_key_later_clears_the_process_local_mark() {
        use super::DefaultRememberMeManager;

        let mut manager = DefaultRememberMeManager::default();
        assert!(manager.is_encryption_key_process_local());

        manager.set_cipher_key(vec![0u8; 16]);

        assert!(
            !manager.is_encryption_key_process_local(),
            "a key the deployment configured outlives the process"
        );
    }
}

/// The transport a [`DefaultRememberMeManager`] stores its bytes through.
///
/// The manager turns an identity into bytes; this trait decides where those
/// bytes go — a cookie, a header, a store — and is the only part of remember-me
/// that knows about a response. Keeping the two apart is what lets the same
/// manager serve the web tree and an application that carries the value another
/// way.
pub trait DefaultRememberMeManagerExt
where
    Self: Send + Sync,
{
    /// Stores the encrypted identity of the subject.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject the value belongs to.
    /// * `serialized` - The encrypted value to store.
    /// * `resp` - The response the value is written to.
    ///
    /// # Errors
    ///
    /// Returns an error when the value cannot be stored.
    fn remember_serialized_identity(
        &self,
        #[cfg(feature = "web")] subject: &dyn WebSubject,
        #[cfg(not(feature = "web"))] subject: &dyn Subject,
        serialized: &[u8],

        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) -> Result<(), BoxError>;
}
