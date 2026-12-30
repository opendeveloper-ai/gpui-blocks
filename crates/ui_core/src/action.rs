use std::fmt;
use std::sync::Arc;

/// An owned, cloneable callback with no backend-specific event or context type.
#[derive(Clone)]
pub struct Action(Arc<dyn Fn() + Send + Sync + 'static>);

impl Action {
    pub fn new(callback: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(callback))
    }

    pub fn invoke(&self) {
        (self.0)();
    }
}

impl fmt::Debug for Action {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Action(..)")
    }
}
