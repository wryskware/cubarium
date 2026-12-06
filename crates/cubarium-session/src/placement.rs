//! Partition the hosted app's inherited CPU allowance before its workers start.
use cubarium_search::es::voxel::pin;
use cubarium_voxel::cpus::{SYSFS_CPU, physical_cores};
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct HostedCpus {
    sim: Vec<usize>,
    presenter: Vec<usize>,
}

impl HostedCpus {
    pub fn current(reserve: usize) -> Self {
        if reserve == 0 || !cfg!(target_os = "linux") {
            return Self::default();
        }
        let Ok(mask) = pin::own_affinity() else { return Self::default() };
        Self::split(&physical_cores(Path::new(SYSFS_CPU), &mask), reserve)
    }

    fn split(cores: &[Vec<usize>], reserve: usize) -> Self {
        let mut cut = cores.len();
        let mut reserved = 0;
        while cut > 1 && reserved < reserve {
            cut -= 1;
            reserved += cores[cut].len();
        }
        if reserved == 0 { return Self::default(); }
        Self {
            sim: cores[..cut].concat(),
            presenter: cores[cut..].concat(),
        }
    }

    /// The child inherits its parent's affinity if placement is unavailable.
    fn place(cpus: &[usize]) -> bool {
        if cpus.is_empty() { return false; }
        match pin::set_affinity(cpus) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("cubarium: could not place thread on {cpus:?}: {e}");
                false
            }
        }
    }

    pub(crate) fn place_sim(&self) -> bool {
        Self::place(&self.sim)
    }

    /// Preserve the automatic worker budget even when a cgroup quota is
    /// narrower than its CPU mask. Affinity can already supply part of the reserve.
    pub(crate) fn place_loop(&self, reserve: usize) -> usize {
        let allowed = || std::thread::available_parallelism().map_or(1, |n| n.get());
        let workers = allowed().saturating_sub(reserve).max(1);
        if self.place_sim() { allowed().saturating_sub(workers) } else { reserve }
    }

    pub fn place_presenter(&self) {
        if Self::place(&self.presenter) && !self.sim.is_empty() {
            *OFF_PRESENTER.lock().unwrap_or_else(|e| e.into_inner()) = self.sim.clone();
        }
    }
}

/// APP-PACE: the CPUs outside the presenter's reserve (the sim's share), recorded when a
/// presenter is placed. Empty while none is: nothing moves then.
static OFF_PRESENTER: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

/// APP-PACE: **move the calling thread off the presenter's reserve** (onto the sim's share of
/// the CPUs) once a presenter has been placed; true when it moved. A thread spawned from the
/// presenter inherits its few pinned CPUs: a helper that works for seconds at a time (the
/// vine bakers, the cover looks' builds) calls this first, or it takes the CPUs the frames
/// are drawn on. A thread whose work belongs beside the presenter (the plant revisions)
/// does not call it and keeps the inherited mask.
pub fn place_off_presenter() -> bool {
    let cpus = OFF_PRESENTER.lock().map(|c| c.clone()).unwrap_or_default();
    !cpus.is_empty() && HostedCpus::place(&cpus)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presenter_reserve_keeps_siblings_together_and_leaves_a_sim_core() {
        let cores = [vec![3, 11], vec![5], vec![7, 15]];
        for (reserve, expected) in [(0, vec![]), (1, vec![7, 15]), (3, vec![5, 7, 15]),
                                    (usize::MAX, vec![5, 7, 15])] {
            let plan = HostedCpus::split(&cores, reserve);
            assert_eq!(plan.presenter, expected);
            if reserve > 0 {
                assert_eq!([plan.sim.clone(), plan.presenter.clone()].concat(), cores.concat());
                assert!(plan.sim.contains(&3));
            }
        }
        assert!(HostedCpus::split(&cores[..1], 1).presenter.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn presenter_children_and_sim_pool_children_inherit_disjoint_cpu_masks() {
        let plan = HostedCpus::current(1);
        if plan.sim.is_empty() { return; }
        let session = crate::Session::with_placement(crate::SessionOptions::default(), plan.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        let sim = tx.clone();
        session.spawn_sim_worker("cpu-mask-test".into(), move || {
            // A pool worker inherits its creating thread's mask.
            std::thread::spawn(move || sim.send(pin::own_affinity().unwrap()).unwrap());
        }).unwrap();
        let guard = std::time::Duration::from_secs(2);
        let sim = rx.recv_timeout(guard).unwrap();
        std::thread::spawn(move || {
            plan.place_presenter();
            let presenter = pin::own_affinity().unwrap();
            std::thread::spawn(move || {
                let worker = pin::own_affinity().unwrap();
                assert_eq!(presenter, worker);
                tx.send(worker).unwrap();
            });
        });
        let revision = rx.recv_timeout(guard).unwrap();
        assert!(sim.iter().all(|cpu| !revision.contains(cpu)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_helper_spawned_by_the_presenter_moves_off_its_reserve_onto_the_sim_share() {
        let plan = HostedCpus::current(1);
        if plan.sim.is_empty() { return; }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            plan.place_presenter();
            let presenter = pin::own_affinity().unwrap();
            let (sim, presenter_set) = (plan.sim.clone(), plan.presenter.clone());
            std::thread::spawn(move || {
                let inherited = pin::own_affinity().unwrap();
                let moved = place_off_presenter();
                tx.send((presenter, presenter_set, inherited, moved, pin::own_affinity().unwrap(), sim)).unwrap();
            });
        });
        let (presenter, presenter_set, inherited, moved, helper, sim) = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        // Before the move the helper sat on the presenter's CPUs; after, on none of them.
        assert_eq!(presenter, inherited);
        assert!(moved);
        let mut sim = sim;
        sim.sort_unstable();
        assert_eq!(helper, sim);
        assert!(helper.iter().all(|cpu| !presenter_set.contains(cpu)));
    }
}
