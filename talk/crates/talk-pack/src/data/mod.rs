//! Semantic data tree: paths, RDF mapping, bootstrap, and the `DataStore` face.

pub mod bootstrap;
pub mod paths;
pub mod rdf;
pub mod store;
pub mod tree;

pub use paths::{
    is_protected_path, parse_path, root_is_allowed, validate_name_value, validate_value, ParsedPath,
};
pub use store::{DataService, DataSettings};
pub use tree::{DataTree, TreeNode, ROOT_DESCRIPTIONS};
