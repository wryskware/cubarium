//! Step 3, the cue field: the senses' and the scent field's due update.

use super::*;

/// The due field update: the senses' field and the scent field, after maintenance and
/// before any controller samples.
pub(super) fn field(fauna: &mut FaunaCore, view: &VoxelView<'_>, flora: &Flora, mut senses: Option<&mut crate::Senses>, start: &TickStart) {
    if let Some(s) = senses.as_deref_mut() {
        if start.tick % crate::UPDATE_TICKS == 0 {
            let fv = flora.view();
            s.update(&view, &fv);
        }
    }
    // SENSES-CORE: the scent field, while a live lineage smells it.
    if start.tick % crate::UPDATE_TICKS == 0 && fauna.scent_wanted() {
        let fv = flora.view();
        let mut field = std::mem::take(&mut fauna.scent);
        field.update(&view, &fv, &fauna.animals, &fauna.config);
        fauna.scent = field;
    }
}
