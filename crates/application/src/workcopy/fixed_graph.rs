// SPDX-License-Identifier: MIT OR Apache-2.0

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zdashstitch_zabbix::{FixedGraphReview, FixedGraphSelection, ReadOnlyGateway};

use super::{
    DraftKind, WorkcopyError, WorkcopyService,
    blueprint::AddWidgetEntry,
    is_fingerprint, now_ms,
    operations::{OP_VERSION_1, Operation},
};

pub(crate) const FIXED_GRAPH: &str = "fixed_graph";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FixedGraphEntry {
    pub seq: u64,
    pub op: String,
    pub op_version: u32,
    pub recorded_at_ms: u64,
    pub base_fingerprint: String,
    pub selection: FixedGraphSelection,
}

impl FixedGraphEntry {
    pub(crate) fn well_formed(&self, base: &str) -> bool {
        self.base_fingerprint == base && is_fingerprint(base) && self.selection.well_formed()
    }

    pub(crate) fn copy_fingerprint(
        &self,
        additions: &[&AddWidgetEntry],
    ) -> Result<String, WorkcopyError> {
        let bytes = serde_json::to_vec(self).map_err(|_| WorkcopyError::new("workcopy_corrupt"))?;
        if additions.is_empty() {
            return Ok(format!("{:x}", Sha256::digest(bytes)));
        }
        let mut digest = Sha256::new();
        digest.update(b"zdashstitch-fixed-graph-and-additions\0");
        digest.update(AddWidgetEntry::copy_fingerprint(additions)?);
        digest.update(bytes);
        Ok(format!("{:x}", digest.finalize()))
    }

    pub(crate) fn replacement_copy_fingerprint(
        &self,
        operations: &[Operation],
    ) -> Result<String, WorkcopyError> {
        let journal = super::operations::to_log(operations)?;
        let bytes =
            serde_json::to_vec(&journal).map_err(|_| WorkcopyError::new("workcopy_corrupt"))?;
        let mut digest = Sha256::new();
        digest.update(b"zdashstitch-fixed-graph-replacement-and-additions\0");
        digest.update(bytes);
        Ok(format!("{:x}", digest.finalize()))
    }
}

#[derive(Serialize)]
pub struct FixedGraphDraft {
    pub revision: u64,
    pub saved_count: usize,
    pub selected_item_ids: Vec<String>,
    pub review: Option<FixedGraphReview>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedGraphEdit {
    pub revision: u64,
    /// Null explicitly restores the dynamic mask for this draft.
    #[serde(deserialize_with = "Option::deserialize")]
    pub selection: Option<FixedGraphSelection>,
}

impl WorkcopyService {
    pub async fn fixed_graph_draft(
        &self,
        local_id: &str,
        reader: &ReadOnlyGateway,
        edit: Option<FixedGraphEdit>,
    ) -> Result<FixedGraphDraft, WorkcopyError> {
        let (file, base, mut log) = self.load_log(local_id)?;
        let unsupported = || WorkcopyError::new("fixed_graph_unavailable");
        let conflict = || WorkcopyError::new("workcopy_changed_concurrently");
        let fixed_at = log
            .iter()
            .position(|op| matches!(op, Operation::FixedGraph(_)));
        let saved = fixed_at.and_then(|index| match &log[index] {
            Operation::FixedGraph(entry) => Some(entry.selection.clone()),
            _ => None,
        });
        if log.iter().any(|op| !op.compatible_with_fixed_graph())
            || file.kind != DraftKind::Dashboard
            || reader.capabilities().version.to_string() != "8.0.0"
            || !file.source.matches_publication_identity(reader)
        {
            return Err(unsupported());
        }
        if edit
            .as_ref()
            .is_some_and(|edit| edit.revision != file.revision)
        {
            return Err(conflict());
        }
        let current = crate::source_check::check_snapshot_source(reader, local_id, &base)
            .await
            .is_ok_and(|status| status.is_current());
        let review = if current {
            reader.fixed_graph_review(&base).await.ok().flatten()
        } else {
            None
        };
        let (revision, saved) = if let Some(edit) = edit {
            if let Some(selection) = &edit.selection {
                if !review
                    .as_ref()
                    .is_some_and(|review| review.contains_selection(selection))
                {
                    return Err(WorkcopyError::new("fixed_graph_selection_changed"));
                }
                if !crate::source_check::check_snapshot_source(reader, local_id, &base)
                    .await
                    .is_ok_and(|status| status.is_current())
                {
                    return Err(WorkcopyError::new("fixed_graph_selection_changed"));
                }
                let seq = if let Some(index) = fixed_at {
                    log[index].seq()
                } else {
                    log.last()
                        .map_or(0, Operation::seq)
                        .checked_add(1)
                        .ok_or_else(|| WorkcopyError::new("workcopy_corrupt"))?
                };
                let operation = Operation::FixedGraph(FixedGraphEntry {
                    seq,
                    op: FIXED_GRAPH.to_owned(),
                    op_version: OP_VERSION_1,
                    recorded_at_ms: now_ms().max(file.updated_at_ms),
                    base_fingerprint: file.base.fingerprint,
                    selection: selection.clone(),
                });
                if let Some(index) = fixed_at {
                    log[index] = operation;
                } else {
                    log.push(operation);
                }
            } else if let Some(index) = fixed_at {
                log.remove(index);
            }
            (
                self.commit_operations(local_id, file.revision, &log)?
                    .revision,
                edit.selection,
            )
        } else {
            if self.load(local_id)?.revision != file.revision {
                return Err(conflict());
            }
            (file.revision, saved)
        };
        // A reopened draft only discloses a previous selection after the
        // same account has proved the current visible inventory again.
        let selected_item_ids = saved
            .as_ref()
            .filter(|selection| {
                review
                    .as_ref()
                    .is_some_and(|review| review.contains_selection(selection))
            })
            .map_or_else(Vec::new, |selection| selection.item_ids.clone());
        Ok(FixedGraphDraft {
            revision,
            saved_count: saved.map_or(0, |selection| selection.item_ids.len()),
            selected_item_ids,
            review,
        })
    }
}
