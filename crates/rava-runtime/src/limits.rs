//! Measured resource failures shared by native and reference execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitKind {
    Budget,
    Allocation,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceLimit {
    pub resource: &'static str,
    pub maximum: Option<u64>,
    pub observed: Option<u64>,
    pub kind: LimitKind,
}
impl ResourceLimit {
    pub const fn budget(resource: &'static str, maximum: u64, observed: Option<u64>) -> Self {
        Self {
            resource,
            maximum: Some(maximum),
            observed,
            kind: LimitKind::Budget,
        }
    }
    pub const fn allocation(resource: &'static str, requested: Option<u64>) -> Self {
        Self {
            resource,
            maximum: None,
            observed: requested,
            kind: LimitKind::Allocation,
        }
    }
}
impl std::fmt::Display for ResourceLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            LimitKind::Allocation => write!(f, "could not reserve {}", self.resource),
            LimitKind::Budget => write!(f, "{} budget exceeded", self.resource),
        }
    }
}
impl super::RuntimeError {
    pub const fn budget(resource: &'static str, maximum: u64, observed: Option<u64>) -> Self {
        Self::Limit(ResourceLimit::budget(resource, maximum, observed))
    }
    pub const fn allocation(resource: &'static str, requested: Option<u64>) -> Self {
        Self::Limit(ResourceLimit::allocation(resource, requested))
    }
}
