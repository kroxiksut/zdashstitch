// SPDX-License-Identifier: MIT OR Apache-2.0

//! Portable project v5 and private local data formats.
//!
//! This module reads and writes in-memory YAML/JSON. Safe filesystem and ZIP
//! access intentionally belongs to P0-03.

mod deployment_state;
mod error;
mod io;
mod local_bindings;
mod metrics;
mod portable_io;
mod profiles;
mod project;
pub mod strict;
mod validation;

pub use deployment_state::{
    DeployedDashboard, DeployedPage, DeployedWidget, DeploymentFormat, DeploymentFormatV2,
    DeploymentState, DeploymentStateV2, DeploymentStatus, DeploymentStorageScope,
};
pub use error::{FormatError, Result};
pub use io::{from_json_str, from_yaml_str, to_json_string, to_yaml_string};
pub use local_bindings::{
    BindingEntry, LocalBindings, LocalBindingsFormat, MetricOverride, StorageScope,
};
pub use metrics::{
    CatalogSource, Diagnostic, ExportProfile, Metric, MetricCatalog, MetricOrigin, MetricSelector,
    MetricsFormat, SourceKind, ValueType,
};
pub use portable_io::{
    MAX_ARCHIVE_ENTRIES, MAX_COMPRESSION_RATIO, MAX_FILE_BYTES, MAX_TOTAL_BYTES, PortableIoError,
    TypedPortableBundle, build_typed_package_bytes, build_typed_yaml_bytes,
    load_typed_project_file, package_entry_hashes, read_typed_package, read_typed_package_bytes,
    write_typed_package,
};
pub use profiles::{
    BLUEPRINT_FORMAT, BlueprintAttributes, BlueprintField, BlueprintFieldValue, BlueprintMetric,
    BlueprintObject, BlueprintParameters, BlueprintRole, BlueprintSize, PROFILE_FORMAT,
    ReusableWidgetType, StyleAttributes, StyleProfile, StyleSection, StyleThreshold,
    WidgetBlueprint,
};
pub use project::{
    Cardinality, CatalogReference, Dashboard, DashboardKind, DashboardRotation, GraphExpansion,
    GraphSeries, HostSelection, ItemExpansion, Layout, MAX_PORTABLE_WIDGET_FIELDS, MetricReference,
    PROJECT_V1_MAX_PAGES, PROJECT_V2_MAX_PAGES, Page, PortableProject, ProjectFormat, ProjectKind,
    ProjectProvenance, ProjectRoot, RegistryState, Role, Selection, TypedProject,
    TypedProjectFormat, Widget, WidgetHeader, ZabbixObjectKind, ZabbixWidgetField,
    ZabbixWidgetFieldValue,
};
pub use validation::{Validate, validate_project, validate_typed_project};
