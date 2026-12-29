//! Optimistic equality guard. No session state is allocated by a proposal.
use super::*;
use crate::{
    digest::sha256,
    project::{Session, guard::conflict, instances::Manifests, patch::ProjectOp},
};

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(in crate::project::patch) struct Approval {
    session_id: String,
    base_revision: u64,
    sha256: String,
}

pub(in crate::project::patch) struct Binding<'a> {
    session: &'a Session,
    id: &'a str,
    prefix: &'a [ProjectOp],
    inputs: String,
}

impl<'a> Binding<'a> {
    pub fn new(
        session: &'a Session,
        id: &'a str,
        prefix: &'a [ProjectOp],
        project: &Project,
        manifests: &Manifests,
    ) -> Result<Self> {
        let base = session.path.parent().unwrap();
        // Include unavailable candidates and fallbacks so a change of resolution
        // order invalidates a proposal, even for a previously static instance.
        let mut modules = BTreeMap::new();
        for source in &project.plugin_sources {
            for path in [&source.path, &source.fallback]
                .into_iter()
                .filter(|s| !s.is_empty())
            {
                let path = base.join(path);
                modules.entry(path.clone()).or_insert_with(|| {
                    crate::io::read_limited(&path, slew_plugin::MAX_MODULE)
                        .ok()
                        .map(|b| sha256(&b))
                });
            }
        }
        let inputs = sha256(
            &serde_json::to_vec(&(&session.sha256, &session.path, &manifests.reads, modules))
                .map_err(invalid)?,
        );
        Ok(Self {
            session,
            id,
            prefix,
            inputs,
        })
    }

    fn approval(&self, op: &Value) -> Approval {
        let base_revision = self.session.revision;
        let bytes = serde_json::to_vec(&(self.id, base_revision, self.prefix, &self.inputs, op))
            .expect("typed operations");
        Approval {
            session_id: self.id.into(),
            base_revision,
            sha256: sha256(&bytes),
        }
    }
    pub fn check(&self, op: &ProjectOp, expected: &Approval) -> Result<()> {
        let mut value = json!(op);
        value.as_object_mut().unwrap().remove("approval");
        let actual = self.approval(&value);
        if expected != &actual {
            return Err(conflict("approval", expected, actual));
        }
        Ok(())
    }
    pub fn bind(&self, value: &mut Value) -> Result<()> {
        value.as_object_mut().unwrap().remove("approval");
        // Round-trip through the same typed operation used by patches.
        *value = json!(ProjectOp::deserialize(&*value).map_err(invalid)?);
        value["approval"] = json!(self.approval(value));
        Ok(())
    }
}
