use super::{ClankSliceSpec, SplitRefusal};
use roger_protocol::RoutingSlot;

pub fn validate(
    _specs: &[ClankSliceSpec],
    _slot_of: &dyn Fn(&str) -> Result<RoutingSlot, String>,
) -> Result<(), SplitRefusal> {
    Err(SplitRefusal::TooFewSlices)
}
