//! A request retains its old owners until every replacement has been admitted.
use super::*;

pub(super) struct Transaction {
    base: usize,
    staged: usize,
    pub(super) work: usize,
    pub(super) peak: usize,
    pub(super) at: Span,
}
// Simultaneously live request/result candidates, empty merge operands, vector
// plans, queue plans, shared helper cursor and the bounded caller-path array.
pub(super) fn workspace() -> usize {
    size_of::<Transaction>()
        + size_of::<Entry<'_, '_>>()
        + size_of::<TransferResult<'_, '_>>()
        + size_of::<Session<'_>>()
        + size_of::<AdmittedTask<Environment<'_, '_>>>()
        + size_of::<AdmittedTask<Value<'_, '_>>>()
        + size_of::<AdmittedTask<GenericFacts<'_, '_>>>()
        + 2 * size_of::<AdmittedTask<CellStore<'_, '_>>>()
        + size_of::<Environment<'_, '_>>()
        + size_of::<Value<'_, '_>>()
        + size_of::<CellStore<'_, '_>>()
        + size_of::<GenericFacts<'_, '_>>()
        + size_of::<VectorGrowth<Entry<'_, '_>>>()
        + 2 * size_of::<VectorGrowth<TransferKey>>()
        + size_of::<VectorGrowth<CallerSite>>()
        + size_of::<VectorGrowth<ContextKey>>()
        + size_of::<VectorGrowth<Option<roles::RoleIndex<'_>>>>()
        + size_of::<contexts::ContextChoice>()
        + size_of::<CallSite>()
        + 2 * size_of::<std::slice::Iter<'_, CallerSite>>()
        + size_of::<&TransferKey>()
        + size_of::<bool>()
        + 2 * size_of::<Vec<usize>>()
        + 3 * size_of::<Vec<u8>>()
        + 2 * size_of::<Option<VecDeque<usize>>>()
        + (65 * 2 + 32) * size_of::<usize>()
}
impl Transaction {
    pub(super) fn new(base: usize, work: usize, at: Span) -> Result<Self, Diagnostic> {
        let mut result = Self {
            base,
            staged: 0,
            work,
            peak: base,
            at,
        };
        result.reserve(workspace())?;
        result.tick(0)?;
        Ok(result)
    }
    pub(super) fn reserve(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        let next = self.staged.saturating_add(bytes);
        let observed = self.base.saturating_add(next);
        if observed > MAXIMUM {
            return Err(type_diagnostics::limit(
                "task summary metadata bytes",
                MAXIMUM,
                observed,
                "R058",
                self.at,
            ));
        }
        self.staged = next;
        self.peak = self.peak.max(observed);
        Ok(())
    }
    pub(super) fn tick(&mut self, steps: usize) -> Result<(), Diagnostic> {
        self.work = self.work.saturating_add(steps);
        if self.work > MAX_WORK {
            return Err(type_diagnostics::limit(
                "task capture analysis steps",
                MAX_WORK,
                self.work,
                "R058",
                self.at,
            ));
        }
        Ok(())
    }
    pub(super) fn lookup(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.tick(1 + crate::package::interface::admission::btree_comparisons(count))
    }
    pub(super) fn release(&mut self, bytes: usize) {
        self.staged = self
            .staged
            .checked_sub(bytes)
            .expect("admitted task workspace");
    }
    pub(super) fn marks(&mut self, count: usize) -> Result<Vec<u8>, Diagnostic> {
        self.tick(count)?;
        let mut result = self.vector(count)?;
        result.resize(count, 0);
        Ok(result)
    }
    pub(super) fn indices(&mut self, count: usize) -> Result<Vec<usize>, Diagnostic> {
        self.vector(count)
    }
    fn live(&self) -> usize {
        self.base + self.staged
    }
    fn session(&mut self) -> Session<'_> {
        Session {
            work: &mut self.work,
            peak: &mut self.peak,
        }
    }
    fn allocation(&self) -> Diagnostic {
        type_diagnostics::limit(
            "task summary metadata bytes",
            MAXIMUM,
            MAXIMUM + 1,
            "R058",
            self.at,
        )
    }
    fn vector<T>(&mut self, capacity: usize) -> Result<Vec<T>, Diagnostic> {
        self.reserve(capacity.saturating_mul(size_of::<T>()))?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(capacity)
            .map_err(|_| self.allocation())?;
        self.reserve((result.capacity() - capacity).saturating_mul(size_of::<T>()))?;
        Ok(result)
    }
    pub(super) fn join_value<'a, 'm>(
        &mut self,
        left: &Value<'a, 'm>,
        right: &Value<'a, 'm>,
    ) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
        let live = self.live();
        let at = self.at;
        let result = self.session().join_value(left, right, live, at)?;
        self.reserve(result.metadata_bytes())?;
        Ok(result)
    }
    pub(super) fn copy_value<'a, 'm>(
        &mut self,
        input: &Value<'a, 'm>,
    ) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
        let live = self.live();
        let at = self.at;
        let result = self.session().copy_value(input, live, at)?;
        self.reserve(result.metadata_bytes())?;
        Ok(result)
    }
    pub(super) fn copy_generic_facts<'a, 'm>(
        &mut self,
        input: &GenericFacts<'a, 'm>,
    ) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
        let live = self.live();
        let at = self.at;
        let result = self.session().copy_generic_facts(input, live, at)?;
        self.reserve(result.metadata_bytes())?;
        Ok(result)
    }
    pub(super) fn join_generic_facts<'a, 'm>(
        &mut self,
        left: &GenericFacts<'a, 'm>,
        right: &GenericFacts<'a, 'm>,
    ) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
        let live = self.live();
        let at = self.at;
        let result = self.session().join_generic_facts(left, right, live, at)?;
        self.reserve(result.metadata_bytes())?;
        Ok(result)
    }
    pub(super) fn equal_generic_facts(
        &mut self,
        left: &GenericFacts<'_, '_>,
        right: &GenericFacts<'_, '_>,
    ) -> Result<bool, Diagnostic> {
        let live = self.live();
        let at = self.at;
        Ok(*self
            .session()
            .equal_generic_facts(left, right, live, at)?
            .value())
    }
    pub(super) fn equal_value(
        &mut self,
        left: &Value<'_, '_>,
        right: &Value<'_, '_>,
    ) -> Result<bool, Diagnostic> {
        let live = self.live();
        let at = self.at;
        Ok(*self.session().equal_value(left, right, live, at)?.value())
    }
    pub(super) fn join_environment<'a, 'm>(
        &mut self,
        left: &Environment<'a, 'm>,
        right: &Environment<'a, 'm>,
    ) -> Result<AdmittedTask<Environment<'a, 'm>>, Diagnostic> {
        let live = self.live();
        let at = self.at;
        let result = self.session().join_environment(left, right, live, at)?;
        self.reserve(result.metadata_bytes())?;
        Ok(result)
    }
    pub(super) fn equal_environment(
        &mut self,
        left: &Environment<'_, '_>,
        right: &Environment<'_, '_>,
    ) -> Result<bool, Diagnostic> {
        let live = self.live();
        let at = self.at;
        Ok(*self
            .session()
            .equal_environment(left, right, live, at)?
            .value())
    }
    pub(super) fn join_store<'a, 'm>(
        &mut self,
        left: &CellStore<'a, 'm>,
        right: &CellStore<'a, 'm>,
    ) -> Result<AdmittedTask<CellStore<'a, 'm>>, Diagnostic> {
        let live = self.live();
        let at = self.at;
        let result = self.session().join_store(left, right, live, at)?;
        self.reserve(result.metadata_bytes())?;
        Ok(result)
    }
    pub(super) fn equal_store(
        &mut self,
        left: &CellStore<'_, '_>,
        right: &CellStore<'_, '_>,
    ) -> Result<bool, Diagnostic> {
        let live = self.live();
        let at = self.at;
        Ok(*self.session().equal_store(left, right, live, at)?.value())
    }
}

pub(super) struct VectorGrowth<T>(Option<Vec<T>>);
impl<T> VectorGrowth<T> {
    pub(super) fn new(
        len: usize,
        capacity: usize,
        added: usize,
        tx: &mut Transaction,
    ) -> Result<Self, Diagnostic> {
        let needed = len.saturating_add(added);
        if needed <= capacity {
            return Ok(Self(None));
        }
        tx.tick(len)?;
        Ok(Self(Some(
            tx.vector(needed.max(capacity.saturating_mul(2)).max(4))?,
        )))
    }
    pub(super) fn commit(self, target: &mut Vec<T>) -> usize {
        let Some(mut replacement) = self.0 else {
            return 0;
        };
        let added = (replacement.capacity() - target.capacity()) * size_of::<T>();
        replacement.append(target);
        *target = replacement;
        added
    }
}
pub(super) fn queue_growth(
    queue: &VecDeque<usize>,
    added: usize,
    tx: &mut Transaction,
) -> Result<Option<VecDeque<usize>>, Diagnostic> {
    let needed = queue.len().saturating_add(added);
    if needed <= queue.capacity() {
        return Ok(None);
    }
    let capacity = needed.max(queue.capacity().saturating_mul(2)).max(4);
    tx.tick(queue.len())?;
    tx.reserve(capacity.saturating_mul(size_of::<usize>()))?;
    let mut result = VecDeque::new();
    result
        .try_reserve_exact(capacity)
        .map_err(|_| tx.allocation())?;
    tx.reserve((result.capacity() - capacity).saturating_mul(size_of::<usize>()))?;
    Ok(Some(result))
}
pub(super) fn commit_queue(
    replacement: Option<VecDeque<usize>>,
    target: &mut VecDeque<usize>,
) -> usize {
    let Some(mut replacement) = replacement else {
        return 0;
    };
    let added = (replacement.capacity() - target.capacity()) * size_of::<usize>();
    replacement.extend(target.drain(..));
    *target = replacement;
    added
}
