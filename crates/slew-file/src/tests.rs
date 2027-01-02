mod agent_ids;
mod gates;
mod generation;
mod limits;

fn encode(mut project: crate::Document) -> crate::Result<Vec<u8>> {
    crate::native::IdentityAssignments::default().complete(&mut project)?;
    crate::serialize_native(&project)
}
