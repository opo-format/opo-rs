//! Reading an object type from a folder or from the text of its `object.ifcx`, and finding
//! nested objects in a folder. The engine and the validator share this.

use std::path::{Path, PathBuf};

use opo_ifcx::{Document, compose, load_object_dir};
use opo_model::TypeDefinition;

use crate::Resolver;

/// Resolves object ids that start with a prefix to folders under a root, e.g.
/// `opo-format.org/library/templates/IfcMember` → `<root>/library/templates/IfcMember`.
pub struct DirResolver {
    /// Id prefix, e.g. `opo-format.org/`.
    pub prefix: String,
    /// Folder the rest of the id is relative to.
    pub root: PathBuf,
}

impl Resolver for DirResolver {
    fn resolve(&self, id: &str) -> Option<TypeDefinition> {
        let rest = id.strip_prefix(&self.prefix)?;
        load_type(&self.root.join(rest)).ok()
    }
}

/// Read the type definition of an object folder (base document only).
pub fn load_type(dir: &Path) -> Result<TypeDefinition, String> {
    let obj = load_object_dir(dir).map_err(|e| e.to_string())?;
    type_of(&obj.base)
}

/// Read the type definition from the text of an `object.ifcx`; `source` names it in errors.
pub fn load_type_json(text: &str, source: &str) -> Result<TypeDefinition, String> {
    type_of(&Document::from_json(text, source).map_err(|e| e.to_string())?)
}

/// The type definition of a base document.
fn type_of(base: &Document) -> Result<TypeDefinition, String> {
    let c = compose(std::slice::from_ref(base)).map_err(|e| e.to_string())?;
    let t = c
        .type_node()
        .ok_or("no type node (a node with opo::object)")?;
    TypeDefinition::from_attributes(&c.node(t).expect("type node exists").attributes)
        .map_err(|e| e.to_string())
}
