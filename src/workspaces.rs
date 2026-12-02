//! Create bspwm desktops from the config.

use std::process::Command;

use crate::config::Workspaces;

/// Monitors in configured order (falls back to bspwm's order).
pub fn monitors(cfg: &Workspaces) -> Vec<String> {
    let connected: Vec<String> = Command::new("bspc")
        .args(["query", "-M", "--names"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_owned).collect())
        .unwrap_or_default();
    if cfg.monitors.is_empty() {
        return connected;
    }
    let mut out: Vec<String> = cfg.monitors.iter().filter(|m| connected.contains(m)).cloned().collect();
    // Connected monitors missing from the config go last, so they still get desktops.
    out.extend(connected.into_iter().filter(|m| !cfg.monitors.contains(m)));
    out
}

/// Set every monitor's desktops. Windows on removed desktops are moved by bspwm.
pub fn apply(cfg: &Workspaces) {
    let per = cfg.per_monitor.max(1);
    for (pos, mon) in monitors(cfg).iter().enumerate() {
        let labels: Vec<String> = (0..per).map(|i| cfg.label(pos, i)).collect();
        let status = Command::new("bspc")
            .args(["monitor", mon, "-d"])
            .args(&labels)
            .status();
        match status {
            Ok(s) if s.success() => {}
            Ok(s) => eprintln!("papershell: bspc monitor {mon} -d failed ({s})"),
            Err(e) => eprintln!("papershell: running bspc: {e}"),
        }
    }
}

/// bspc desktop selector for workspace number `n` (1-based, as labeled).
///   restart_per_monitor = true  → desktop n of the focused monitor
///   restart_per_monitor = false → numbering runs across monitors in config order
pub fn selector(cfg: &Workspaces, n: usize) -> Option<String> {
    if n == 0 {
        return None;
    }
    if cfg.restart_per_monitor {
        return (n <= cfg.per_monitor).then(|| format!("focused:^{n}"));
    }
    let per = cfg.per_monitor.max(1);
    let mons = monitors(cfg);
    mons.get((n - 1) / per).map(|m| format!("{m}:^{}", (n - 1) % per + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_numbering_targets_focused_monitor() {
        let w = Workspaces { restart_per_monitor: true, ..Workspaces::default() };
        assert_eq!(selector(&w, 2).as_deref(), Some("focused:^2"));
        assert_eq!(selector(&w, 4), None);
        assert_eq!(selector(&w, 0), None);
    }
}
