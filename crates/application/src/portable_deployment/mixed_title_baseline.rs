// SPDX-License-Identifier: MIT OR Apache-2.0

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zdashstitch_core::formats::{DeploymentStateV2, ProjectRoot, TypedPortableBundle, Widget};

use crate::portable_lld_review::bundle_fingerprint;
use crate::workcopy::{WorkcopyError, is_fingerprint};

const DOMAIN: &[u8] = b"zdashstitch-mixed-title-deployment-baseline-v1\0";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "format", content = "fingerprint", deny_unknown_fields)]
pub(crate) enum MixedTitleBundleFingerprint {
    #[serde(rename = "zdashstitch.mixed-title-bundle/v1")]
    V1(String),
    #[serde(rename = "zdashstitch.shared-role-bundle/v1")]
    SharedRole(String),
}

impl MixedTitleBundleFingerprint {
    pub(crate) fn from_bundle(bundle: &TypedPortableBundle) -> Result<Option<Self>, WorkcopyError> {
        let mut normalized = bundle.clone();
        let ProjectRoot::Dashboard(root) = &mut normalized.project.root else {
            return Ok(None);
        };
        let [page] = root.pages.as_mut_slice() else {
            return Ok(None);
        };
        let [Widget::Graph { title, .. }, Widget::ItemValue { .. }] = page.widgets.as_mut_slice()
        else {
            return Ok(None);
        };
        title.clear();
        bundle_fingerprint(&normalized).map(|fingerprint| Some(Self::V1(fingerprint)))
    }

    pub(crate) fn valid(&self) -> bool {
        let (Self::V1(fingerprint) | Self::SharedRole(fingerprint)) = self;
        is_fingerprint(fingerprint)
    }

    pub(crate) fn exact_bundle(bundle: &TypedPortableBundle) -> Result<Self, WorkcopyError> {
        bundle_fingerprint(bundle).map(Self::SharedRole)
    }

    pub(crate) fn is_exact_bundle(&self) -> bool {
        matches!(self, Self::SharedRole(_))
    }

    pub(crate) fn bind(
        &self,
        state: &DeploymentStateV2,
        endpoint_fingerprint: &str,
    ) -> Result<MixedTitleBaseline, WorkcopyError> {
        let bytes = serde_json::to_vec(&(self, state, endpoint_fingerprint))
            .map_err(|_| super::unverified())?;
        let mut digest = Sha256::new();
        digest.update(DOMAIN);
        digest.update(bytes);
        Ok(MixedTitleBaseline {
            bundle: self.clone(),
            deployment_fingerprint: format!("{:x}", digest.finalize()),
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MixedTitleBaseline {
    pub(crate) bundle: MixedTitleBundleFingerprint,
    deployment_fingerprint: String,
}

impl MixedTitleBaseline {
    pub(crate) fn valid(&self) -> bool {
        self.bundle.valid() && is_fingerprint(&self.deployment_fingerprint)
    }

    pub(crate) fn matches(&self, state: &DeploymentStateV2, endpoint_fingerprint: &str) -> bool {
        self.valid()
            && self
                .bundle
                .bind(state, endpoint_fingerprint)
                .is_ok_and(|bound| bound == *self)
    }
}
