use crate::*;

/// Eases a freshly opened context menu into place. Kept separate from the card animation step so the big lifecycle
/// module stays within the ADR-0001 size ceiling.
pub(crate) fn step_menu(s: &mut St, dt: f32, motion: bool, moving: &mut bool) {
    let Some(m) = s.menu.as_mut() else { return };
    if !motion {
        m.f = 1.0;
        return;
    }
    if m.f < 1.0 {
        m.f = (m.f + (1.0 - m.f) * (1.0 - (-dt * 22.0).exp())).min(1.0);
        if m.f > 0.99 {
            m.f = 1.0;
        } else {
            *moving = true;
        }
    }
}
