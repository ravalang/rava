//! Complete-source scheduling precedes all-row semantic admission.
pub(crate) mod check;
pub(crate) mod link;
pub(crate) mod originals;
pub(crate) mod ownership;
pub(crate) mod routes;
pub(crate) mod schedule;
pub(crate) mod standard;

#[cfg(test)]
pub(crate) mod test_support;
