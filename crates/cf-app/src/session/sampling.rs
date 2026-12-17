//! Cached running-process CPU/RAM sampling and zero-`OpenProcess` fast-path
//! cleanup previewing.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use cf_cleanup::{CleanupPlan, WindowsProcesses};
use cf_core::CleanupTarget;

/// How long [`super::preview_cleanup`] watches programs to estimate their CPU use
/// when no recent baseline reading is cached yet.
pub(super) const CPU_SAMPLE: Duration = Duration::from_millis(600);

/// A sample younger than this is reused, so opening several workspaces (or both
/// sides of one) does not repeat the measurement.
const SAMPLE_MAX_AGE: Duration = Duration::from_secs(3);

/// A previous raw process snapshot within this window lets a fresh reading
/// compute CPU use from the delta in a single scan with zero sleep.
const DELTA_MIN_AGE: Duration = Duration::from_millis(200);
const DELTA_MAX_AGE: Duration = Duration::from_secs(15);

/// The running programs with memory and recent CPU use, measured at most once
/// per [`SAMPLE_MAX_AGE`]. Concurrent callers wait for the one measurement in
/// progress instead of each starting their own.
pub fn running_apps_cached() -> Vec<cf_cleanup::RunningApp> {
    running_apps_sampled(false)
}

struct SampleCacheState {
    cached: Option<(Instant, Vec<cf_cleanup::RunningApp>)>,
    baseline: Option<(Instant, Vec<cf_windows::ProcessInfo>)>,
}

fn sample_cache() -> &'static Mutex<SampleCacheState> {
    static CACHE: OnceLock<Mutex<SampleCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(SampleCacheState {
            cached: None,
            baseline: None,
        })
    })
}

/// [`running_apps_cached`], or a new measurement when `fresh` (the Refresh button).
///
/// When a prior raw process snapshot exists between [`DELTA_MIN_AGE`] and
/// [`DELTA_MAX_AGE`] old, CPU% is computed directly from the delta against one
/// new snapshot (zero blocking sleep).
pub fn running_apps_sampled(fresh: bool) -> Vec<cf_cleanup::RunningApp> {
    use cf_cleanup::Processes as _;
    let mut state = sample_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, apps)) = state.cached.as_ref().filter(|_| !fresh) {
        if at.elapsed() < SAMPLE_MAX_AGE {
            return apps.clone();
        }
    }
    let own_session = WindowsProcesses.own_session();
    let protected_pids = WindowsProcesses.protected_pids();
    let cpus = WindowsProcesses.logical_cpus();

    let delta_apps = state.baseline.as_ref().and_then(|(prev_at, prev)| {
        let elapsed = prev_at.elapsed();
        (elapsed >= DELTA_MIN_AGE && elapsed <= DELTA_MAX_AGE).then(|| {
            let after = WindowsProcesses.list();
            let apps = cf_cleanup::running_apps_from_samples(
                prev,
                &after,
                elapsed,
                own_session,
                &protected_pids,
                cpus,
            );
            (apps, after)
        })
    });

    let (apps, after) = match delta_apps {
        Some(pair) => pair,
        None => {
            let before = WindowsProcesses.list();
            let started = Instant::now();
            std::thread::sleep(CPU_SAMPLE);
            let after = WindowsProcesses.list();
            let apps = cf_cleanup::running_apps_from_samples(
                &before,
                &after,
                started.elapsed(),
                own_session,
                &protected_pids,
                cpus,
            );
            (apps, after)
        }
    };
    state.baseline = Some((Instant::now(), after));
    state.cached = Some((Instant::now(), apps.clone()));
    apps
}

/// The plan for `targets` against what is running now.
pub(super) fn plan_now(
    targets: &[CleanupTarget],
    keep: &HashSet<String>,
    fresh: bool,
) -> CleanupPlan {
    // No rules, nothing to preview: skip the CPU measurement, which waits
    // CPU_SAMPLE (it was most of a dry run's time for a workspace without rules).
    if targets.is_empty() {
        return cf_cleanup::plan(targets, keep, &[]);
    }
    // Reuse a fresh cached sample without doing an extra OS process scan.
    if !fresh {
        let state = sample_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, apps)) = state.cached.as_ref() {
            if at.elapsed() < SAMPLE_MAX_AGE {
                return cf_cleanup::plan(targets, keep, apps);
            }
        }
    }
    // Cheap zero-OpenProcess snapshot check first: if none of the listed
    // targets are running at all, skip opening process handles and measuring CPU.
    if let Ok(names) = cf_windows::running_process_names() {
        let target_names: HashSet<String> = targets
            .iter()
            .map(|t| crate::workspace::normalize_process_stem(&t.process))
            .collect();
        let any_target_running = names
            .iter()
            .any(|name| target_names.contains(&crate::workspace::normalize_process_stem(name)));
        if !any_target_running {
            return cf_cleanup::plan(targets, keep, &[]);
        }
    }
    let apps = running_apps_sampled(fresh);
    cf_cleanup::plan(targets, keep, &apps)
}
