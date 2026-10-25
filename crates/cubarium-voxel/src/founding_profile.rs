//! Opt-in founding wall trace (`CUBARIUM_FOUNDING_PROFILE` set): nested inclusive and exclusive
//! times per stage, printed as `founding_profile` lines when the root stage ends. Compiled with or
//! without the `profile` feature; no clocks or allocation when the variable is unset. Labels
//! describe code stages, never simulation state. Measurement only.
use std::{
    cell::RefCell, collections::BTreeMap, marker::PhantomData, rc::Rc, sync::OnceLock,
    time::Instant,
};

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CUBARIUM_FOUNDING_PROFILE").is_some())
}
struct Frame {
    path: String,
    at: Instant,
    children: u128,
}
#[derive(Default)]
struct Trace {
    stack: Vec<Frame>,
    rows: BTreeMap<String, (u128, u128, u64)>,
}
thread_local! { static TRACE: RefCell<Trace> = RefCell::new(Trace::default()); }

/// A thread-local scope. Must drop in nesting order on its creating thread.
pub struct Span {
    on: bool,
    _local: PhantomData<Rc<()>>,
}
pub fn span(label: &str) -> Span {
    let on = enabled();
    if on {
        TRACE.with_borrow_mut(|trace| {
            let path = trace.stack.last().map_or_else(
                || label.to_owned(),
                |parent| format!("{}.{}", parent.path, label),
            );
            trace.stack.push(Frame {
                path,
                at: Instant::now(),
                children: 0,
            });
        });
    }
    Span {
        on,
        _local: PhantomData,
    }
}
impl Span {
    /// Finish this stage and start a sibling stage.
    pub fn next(&mut self, label: &str) {
        self.finish();
        *self = span(label);
    }
    fn finish(&mut self) {
        if !self.on {
            return;
        }
        self.on = false;
        TRACE.with_borrow_mut(|trace| {
            let frame = trace.stack.pop().expect("balanced founding trace");
            let ns = frame.at.elapsed().as_nanos();
            let row = trace.rows.entry(frame.path).or_default();
            row.0 += ns;
            row.1 += ns.saturating_sub(frame.children);
            row.2 += 1;
            if let Some(parent) = trace.stack.last_mut() { parent.children += ns; }
            else {
                for (path, (inclusive, exclusive, calls)) in std::mem::take(&mut trace.rows) {
                    eprintln!("founding_profile {{\"path\":\"{path}\",\"inclusive_s\":{:.9},\"exclusive_s\":{:.9},\"calls\":{calls}}}",
                        inclusive as f64 / 1e9, exclusive as f64 / 1e9);
                }
            }
        });
    }
}
impl Drop for Span {
    fn drop(&mut self) {
        self.finish();
    }
}
