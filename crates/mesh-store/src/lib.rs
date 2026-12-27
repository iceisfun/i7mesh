//! Files: the portable `.i7mesh` snapshot (docs/FORMAT.md), geometry export, the user profile.
//!
//! Nothing here touches the UI or the undo history. Loading returns a new [`Document`]; the caller
//! hands it to `Engine::load_document`.

mod atomic;
mod container;
mod export;
mod import;
mod json;
mod live_record;
mod polygon;
mod profile;
mod scene_record;
mod snapshot;

pub use container::object_digest;
pub use export::{ExportReport, ExportScope, ObjOptions, StlOptions, UpAxis, export_obj, export_stl};
pub use import::{ImportedObject, ObjImport, ObjImportOptions, import_obj};
pub use polygon::{decode_polygon, encode_polygon};
pub use profile::Profile;
pub use snapshot::{LoadReport, SaveReport, load, save, save_copy};

use mesh_core::Support;
use mesh_scene::SceneError;
use mesh_topology::TopoError;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feature {
    LoadSnapshot,
    SaveSnapshot,
    ExportObj,
    ExportStl,
    ImportObj,
    ImportStl,
    Export3mf,
    ExportGlb,
}

/// What works in this build. Flip an entry when it is done and tested; the File menu follows.
pub const fn support(feature: Feature) -> Support {
    use Support::{Planned, Ready};
    match feature {
        Feature::LoadSnapshot | Feature::SaveSnapshot | Feature::ExportObj | Feature::ExportStl | Feature::ImportObj => Ready,
        Feature::ImportStl => Planned("STL import is not implemented yet"),
        Feature::Export3mf => Planned("3MF export is not implemented yet"),
        Feature::ExportGlb => Planned("GLB export is not implemented yet"),
    }
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("{0} is not implemented yet")]
    NotImplemented(&'static str),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("not an i7mesh file: {0}")]
    NotASnapshot(String),
    /// Written by a newer version. The file is left alone.
    #[error("the file needs '{0}', which this version does not know")]
    UnsupportedFeature(String),
    /// Digest, length, reference or structure does not hold. Names the record.
    #[error("damaged record {record}: {problem}")]
    Damaged { record: String, problem: String },
    /// Opening it would take more memory than there is.
    #[error("{0}")]
    TooLarge(String),
    #[error(transparent)]
    Topology(#[from] TopoError),
    #[error(transparent)]
    Scene(#[from] SceneError),
    #[error("nothing to export: {0}")]
    NothingToExport(String),
    #[error("nothing to import: {0}")]
    NothingToImport(String),
    /// The content cannot be written without changing what it means.
    #[error("cannot export: {0}")]
    CannotExport(String),
    /// The old file, if there is one, was not touched.
    #[error("cannot save: {0}")]
    CannotSave(String),
    /// A text file that breaks its format.
    #[error("line {line}: {problem}")]
    BadInput { line: usize, problem: String },
}

impl StoreError {
    pub(crate) fn io(path: &Path) -> impl Fn(std::io::Error) -> StoreError + '_ {
        move |source| StoreError::Io { path: path.to_owned(), source }
    }

    pub(crate) fn damaged(record: impl Into<String>, problem: impl ToString) -> StoreError {
        StoreError::Damaged { record: record.into(), problem: problem.to_string() }
    }
}
