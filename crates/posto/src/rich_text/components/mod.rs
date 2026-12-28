//! How the body shows components: as rows, which read as what they hold and
//! open to their props.

mod parts;
mod rows;

use super::nodes::NodeRef;
use gpui_kit::App;
use posto_core::project::adapter::ComponentRef;

pub use posto_engine::body::components::{Act, Spot};
pub use posto_engine::body::Facts;

impl NodeRef {
    pub fn act(&self, act: Act, cx: &mut App) {
        let id = self.id;
        self.editor
            .update(cx, |editor, cx| editor.act(id, act, cx))
            .ok();
    }

    /// Adds this component, or asks which.
    pub fn add(&self, spot: Spot, component: Option<ComponentRef>, cx: &mut App) {
        let id = self.id;
        self.editor
            .update(cx, |editor, cx| editor.add_beside(id, spot, component, cx))
            .ok();
    }
}
