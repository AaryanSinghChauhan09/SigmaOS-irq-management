#![forbid(unsafe_code)]
//! SigmaOS-irq-management — interrupt inventory & affinity inspection.
//!
//! Parses /proc/interrupts, per-IRQ affinity masks, and balance
//! hints (e.g. IRQs pinned to CPU0, unbound MSI-X vectors).

/// CPU count.
pub fn cpu_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

/// One interrupt line from /proc/interrupts.
#[derive(Debug, Clone)]
pub struct IrqLine {
    pub irq: u32,
    pub counts: Vec<u64>,          // per-CPU counts
    pub name: String,              // e.g. IR-PCI-MSIX-...
    pub type_edge: Option<String>, // e.g. "8-edge"
    pub device: Option<String>,    // trailing device name (e.g. vmd0)
}

impl IrqLine {
    pub fn total(&self) -> u64 {
        self.counts.iter().sum()
    }
    pub fn hot_cpu(&self) -> Option<(usize, u64)> {
        self.counts
            .iter()
            .enumerate()
            .max_by_key(|(_, c)| *c)
            .map(|(i, c)| (i, *c))
    }
}

/// Parse /proc/interrupts text.
pub fn parse_interrupts(text: &str) -> Vec<IrqLine> {
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with(" IRQ") || l.starts_with('#') {
            continue;
        }
        let Some((irq_s, rest)) = l.split_once(':') else {
            continue;
        };
        let Ok(irq) = irq_s.trim().parse::<u32>() else {
            continue;
        };
        let toks: Vec<&str> = rest.split_whitespace().collect();
        let mut counts = Vec::new();
        let mut idx = 0;
        while idx < toks.len() {
            match toks[idx].parse::<u64>() {
                Ok(v) => {
                    counts.push(v);
                    idx += 1;
                }
                Err(_) => break,
            }
        }
        if counts.is_empty() {
            continue;
        }
        // remaining tokens: [name words...] [N-edge|N-level] [device?]
        let tail = &toks[idx..];
        let type_pos = tail
            .iter()
            .position(|t| t.ends_with("-edge") || t.ends_with("-level"));
        let (name, type_edge, device) = match type_pos {
            Some(p) => (
                tail[..p].join(" "),
                Some(tail[p].to_string()),
                tail.get(p + 1).map(|s| s.to_string()),
            ),
            None => (tail.join(" "), None, None),
        };
        out.push(IrqLine {
            irq,
            counts,
            name,
            type_edge,
            device,
        });
    }
    out
}

/// Read /proc/interrupts live.
pub fn live_interrupts() -> Vec<IrqLine> {
    std::fs::read_to_string("/proc/interrupts")
        .map(|t| parse_interrupts(&t))
        .unwrap_or_default()
}

/// Read /proc/irq/<n>/smp_affinity_list.
pub fn affinity_list(irq: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/irq/{irq}/smp_affinity_list"))
        .ok()
        .map(|s| s.trim().to_string())
}

/// Read /proc/irq/<n>/smp_affinity (hex mask).
pub fn affinity_mask(irq: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/irq/{irq}/smp_affinity"))
        .ok()
        .map(|s| s.trim().to_string())
}

/// Parse "0-3,5,7-9" style CPU lists.
pub fn parse_cpu_list(s: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in s.trim().split(',') {
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(lo), Ok(hi)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
                out.extend(lo..=hi);
            }
        } else if let Ok(n) = part.trim().parse::<usize>() {
            out.push(n);
        }
    }
    out
}

/// IRQs with non-default affinity (not all CPUs).
pub fn restricted_irqs() -> Vec<(u32, String)> {
    let ncpu = cpu_count();
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/proc/irq") {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Ok(irq) = name.parse::<u32>() {
                if let Some(list) = affinity_list(irq) {
                    let cpus = parse_cpu_list(&list);
                    if !cpus.is_empty() && cpus.len() < ncpu {
                        out.push((irq, list));
                    }
                }
            }
        }
    }
    out.sort();
    out
}

/// Interrupt balance report: IRQs with >90% of hits on one CPU.
pub fn imbalance_report(lines: &[IrqLine], threshold: f64) -> Vec<(u32, usize, f64)> {
    let mut out = Vec::new();
    for l in lines {
        let total = l.total();
        if total < 1000 {
            continue;
        } // ignore noise
        if let Some((cpu, c)) = l.hot_cpu() {
            let frac = c as f64 / total as f64;
            if frac >= threshold {
                out.push((l.irq, cpu, frac));
            }
        }
    }
    out.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// Summary stats.
pub fn summary(lines: &[IrqLine]) -> (usize, u64, u64) {
    let total_irqs = lines.len();
    let grand: u64 = lines.iter().map(|l| l.total()).sum();
    let max = lines.iter().map(|l| l.total()).max().unwrap_or(0);
    (total_irqs, grand, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sample() {
        let t = "           CPU0       CPU1       CPU2       CPU3       \n \
                   0:         10         20          5          0   IO-APIC    2-edge      timer\n \
                   1:          5          0          0          0   IO-APIC    1-edge      i8042\n \
                 NMI:          0          0          0          0   Non-maskable interrupts\n";
        let v = parse_interrupts(t);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].irq, 0);
        assert_eq!(v[0].counts, vec![10, 20, 5, 0]);
        assert_eq!(v[0].total(), 35);
        assert_eq!(v[0].device.as_deref(), Some("timer"));
        assert_eq!(v[1].irq, 1);
    }

    #[test]
    fn cpu_list_parse() {
        assert_eq!(parse_cpu_list("0-3,5,7-9"), vec![0, 1, 2, 3, 5, 7, 8, 9]);
        assert_eq!(parse_cpu_list("4"), vec![4]);
    }

    #[test]
    fn imbalance_detected() {
        let l = IrqLine {
            irq: 1,
            counts: vec![5000, 1, 1, 1],
            name: "x".into(),
            type_edge: None,
            device: None,
        };
        let r = imbalance_report(&[l], 0.9);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].1, 0);
    }

    #[test]
    fn live_parse_ok() {
        let v = live_interrupts();
        assert!(!v.is_empty());
        assert!(v.iter().any(|l| l.counts.len() == cpu_count()));
    }
}
