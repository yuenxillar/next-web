use lopdf::Document;
use lopdf::encryption::crypt_filters::{Aes128CryptFilter, Aes256CryptFilter, CryptFilter};
use lopdf::encryption::{EncryptionState, EncryptionVersion};
use rand::Rng;
use std::collections::BTreeMap;
use std::sync::Arc;

pub use lopdf::encryption::Permissions;

use crate::{error::pdf_error::PdfError, operation::PdfOperation};

/// Encryption algorithm to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EncryptionAlgorithm {
    /// PDF 1.5 / V4 AES-128 encryption.
    Aes128,
    /// PDF 2.0 / V5 AES-256 encryption (default, strongest).
    #[default]
    Aes256,
}

/// All owner/user permissions (default).
pub fn all_permissions() -> Permissions {
    Permissions::PRINTABLE
        | Permissions::MODIFIABLE
        | Permissions::COPYABLE
        | Permissions::ANNOTABLE
        | Permissions::FILLABLE
        | Permissions::COPYABLE_FOR_ACCESSIBILITY
        | Permissions::ASSEMBLABLE
        | Permissions::PRINTABLE_IN_HIGH_QUALITY
}

/// Detailed encryption configuration.
#[derive(Debug, Clone)]
pub struct PdfEncryptOptions {
    pub owner_password: String,
    pub user_password: String,
    pub algorithm: EncryptionAlgorithm,
    pub permissions: Permissions,
    pub encrypt_metadata: bool,
}

impl Default for PdfEncryptOptions {
    fn default() -> Self {
        Self {
            owner_password: String::new(),
            user_password: String::new(),
            algorithm: EncryptionAlgorithm::Aes256,
            permissions: all_permissions(),
            encrypt_metadata: true,
        }
    }
}

impl PdfEncryptOptions {
    pub fn new(owner_password: impl Into<String>, user_password: impl Into<String>) -> Self {
        Self {
            owner_password: owner_password.into(),
            user_password: user_password.into(),
            ..Self::default()
        }
    }

    pub fn with_algorithm(mut self, algorithm: EncryptionAlgorithm) -> Self {
        self.algorithm = algorithm;
        self
    }

    pub fn with_permissions(mut self, permissions: Permissions) -> Self {
        self.permissions = permissions;
        self
    }

    pub fn with_encrypt_metadata(mut self, encrypt_metadata: bool) -> Self {
        self.encrypt_metadata = encrypt_metadata;
        self
    }
}

pub struct PdfEncryptOperation {
    pub owner_password: String,
    pub user_password: String,
    pub algorithm: EncryptionAlgorithm,
    pub permissions: Permissions,
    pub encrypt_metadata: bool,
}

impl PdfEncryptOperation {
    /// Create an encryption operation (owner and user password are the same).
    pub fn new<T: Into<String>>(password: T) -> Self {
        let password = password.into();
        Self::with_pairs(password.clone(), password)
    }

    /// Create an encryption operation with distinct owner/user passwords.
    pub fn with_pairs<T: Into<String>, U: Into<String>>(owner: T, user: U) -> Self {
        Self {
            owner_password: owner.into(),
            user_password: user.into(),
            algorithm: EncryptionAlgorithm::Aes256,
            permissions: all_permissions(),
            encrypt_metadata: true,
        }
    }

    pub fn with_options(options: PdfEncryptOptions) -> Self {
        Self {
            owner_password: options.owner_password,
            user_password: options.user_password,
            algorithm: options.algorithm,
            permissions: options.permissions,
            encrypt_metadata: options.encrypt_metadata,
        }
    }

    pub fn with_algorithm(mut self, algorithm: EncryptionAlgorithm) -> Self {
        self.algorithm = algorithm;
        self
    }

    pub fn with_permissions(mut self, permissions: Permissions) -> Self {
        self.permissions = permissions;
        self
    }
}

impl PdfOperation<()> for PdfEncryptOperation {
    fn execute(self, doc: &mut Document) -> Result<(), PdfError> {
        if doc.is_encrypted() {
            return Err(PdfError::AnalysisError(
                "The document has been encrypted, please decrypt it before setting a new password"
                    .to_string(),
            ));
        }

        // Encryption requires a file /ID in the trailer; generate one when missing.
        if doc.trailer.get(b"ID").is_err() {
            let mut rng = rand::thread_rng();
            let mut first = [0u8; 16];
            let mut second = [0u8; 16];
            rng.fill(&mut first);
            rng.fill(&mut second);
            doc.trailer.set(
                "ID",
                lopdf::Object::Array(vec![
                    lopdf::Object::String(first.to_vec(), lopdf::StringFormat::Literal),
                    lopdf::Object::String(second.to_vec(), lopdf::StringFormat::Literal),
                ]),
            );
        }

        let state = match self.algorithm {
            EncryptionAlgorithm::Aes256 => {
                let filter_name = b"StdCF".to_vec();
                let crypt_filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
                let crypt_filters = BTreeMap::from([(filter_name.clone(), crypt_filter)]);
                let mut file_encryption_key = [0u8; 32];
                let mut rng = rand::thread_rng();
                rng.fill(&mut file_encryption_key);

                let version = EncryptionVersion::V5 {
                    encrypt_metadata: self.encrypt_metadata,
                    crypt_filters,
                    file_encryption_key: &file_encryption_key,
                    stream_filter: filter_name.clone(),
                    string_filter: filter_name,
                    owner_password: &self.owner_password,
                    user_password: &self.user_password,
                    permissions: self.permissions,
                };
                EncryptionState::try_from(version)
                    .map_err(|e| PdfError::Custom(format!("Failed to build encryption state: {e:?}")))?
            }
            EncryptionAlgorithm::Aes128 => {
                let filter_name = b"StdCF".to_vec();
                let crypt_filter: Arc<dyn CryptFilter> = Arc::new(Aes128CryptFilter);
                let crypt_filters = BTreeMap::from([(filter_name.clone(), crypt_filter)]);
                let version = EncryptionVersion::V4 {
                    document: doc,
                    encrypt_metadata: self.encrypt_metadata,
                    crypt_filters,
                    stream_filter: filter_name.clone(),
                    string_filter: filter_name,
                    owner_password: &self.owner_password,
                    user_password: &self.user_password,
                    permissions: self.permissions,
                };
                EncryptionState::try_from(version)
                    .map_err(|e| PdfError::Custom(format!("Failed to build encryption state: {e:?}")))?
            }
        };

        doc.encrypt(&state)
            .map_err(|e| PdfError::Custom(format!("Encryption execution failed: {e:?}")))?;
        Ok(())
    }
}
