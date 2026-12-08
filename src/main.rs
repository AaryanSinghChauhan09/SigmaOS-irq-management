#![forbid(unsafe_code)]
use std::env;

fn main() {
    let args: Vec<String> = env::args().collect();
    let lines = irq_management::live_interrupts();
    match args.get(1).map(|s| s.as_str()).unwrap_or("summary") {
        "top" => {
            let mut sorted = lines.clone();
            sorted.sort_by_key(|l| std::cmp::Reverse(l.total()));
            for l in sorted.iter().take(15) {
                println!(
                    "{:>5} {:>12} {:<40} {}",
                    l.irq,
                    l.total(),
                    l.name,
                    l.device.clone().unwrap_or_default()
                );
            }
        }
        "imbalance" => {
            for (irq, cpu, frac) in irq_management::imbalance_report(&lines, 0.9) {
                println!("irq {irq}: {:.0}% on CPU{cpu}", frac * 100.0);
            }
        }
        "affinity" => {
            for (irq, list) in irq_management::restricted_irqs() {
                println!("irq {irq}: {list}");
            }
        }
        "info" if args.len() > 2 => {
            if let Ok(n) = args[2].parse::<u32>() {
                println!(
                    "irq {n}: affinity_list={:?} mask={:?}",
                    irq_management::affinity_list(n),
                    irq_management::affinity_mask(n)
                );
            }
        }
        _ => {
            let (n, total, max) = irq_management::summary(&lines);
            println!("irqs={n} total_interrupts={total} busiest={max}");
        }
    }
}
