//! Files too large for the database (report logs), behind `object_store`: a local directory
//! today, any S3-compatible service with the `s3` feature.

use crate::config::StorageConfig;
use crate::errors::{ApiError, ApiResult};
use object_store::local::LocalFileSystem;
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt};
use std::sync::Arc;

#[derive(Clone)]
pub struct Storage(Arc<dyn ObjectStore>);

impl Storage {
    pub fn new(config: &StorageConfig) -> Result<Self, String> {
        match config {
            StorageConfig::Local(dir) => {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
                }
                let store = LocalFileSystem::new_with_prefix(dir).map_err(|e| e.to_string())?;
                Ok(Self(Arc::new(store)))
            }
            #[cfg(feature = "s3")]
            StorageConfig::S3 { bucket } => {
                let store = object_store::aws::AmazonS3Builder::from_env()
                    .with_bucket_name(bucket)
                    .build()
                    .map_err(|e| e.to_string())?;
                Ok(Self(Arc::new(store)))
            }
            #[cfg(not(feature = "s3"))]
            StorageConfig::S3 { .. } => Err("this binary was built without the s3 feature".into()),
        }
    }

    pub async fn put(&self, key: &str, content: String) -> ApiResult<()> {
        self.0
            .put(&Path::from(key), content.into())
            .await
            .map_err(ApiError::internal)?;
        Ok(())
    }

    pub async fn get(&self, key: &str) -> ApiResult<Vec<u8>> {
        let found = self
            .0
            .get(&Path::from(key))
            .await
            .map_err(ApiError::internal)?;
        Ok(found.bytes().await.map_err(ApiError::internal)?.to_vec())
    }

    /// Deleting a file that is already gone succeeds.
    pub async fn delete(&self, key: &str) -> ApiResult<()> {
        match self.0.delete(&Path::from(key)).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(ApiError::internal(e)),
        }
    }
}
