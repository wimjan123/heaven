//! `--times`: how long the card takes for a picture, and what it spends that on.

use std::collections::BTreeMap;

use heaven_gpu::Timing;

/// So many more pictures are drawn to measure.
pub const PICTURES: u32 = 90;

/// Each step of a picture, with all its times.
#[derive(Default)]
pub struct Times {
    steps: BTreeMap<&'static str, Vec<f32>>,
    whole: Vec<f32>,
}

impl Times {
    pub fn add(&mut self, times: &[Timing]) {
        if times.is_empty() {
            return;
        }
        let mut here: BTreeMap<&'static str, f32> = BTreeMap::new();
        times.iter().for_each(|it| *here.entry(it.name).or_default() += it.ms);
        here.into_iter().for_each(|(name, ms)| self.steps.entry(name).or_default().push(ms));
        self.whole.push(times.iter().map(|it| it.ms).sum());
    }

    /// The quickest pictures say what it costs. The middle one also has what others did on the card.
    pub fn says(mut self) -> String {
        let quick = |all: &mut Vec<f32>| {
            all.sort_by(f32::total_cmp);
            [10, 50, 95].map(|part| all.get(all.len() * part / 100).copied().unwrap_or(0.0))
        };
        let [best, middle, slow] = quick(&mut self.whole);
        let mut steps: Vec<_> = self.steps.iter_mut().map(|(name, all)| (*name, quick(all)[0])).filter(|it| it.1 >= 0.05).collect();
        steps.sort_by(|a, b| b.1.total_cmp(&a.1));
        let steps: Vec<_> = steps.iter().map(|(name, ms)| format!("{name} {ms:.2}")).collect();
        format!("  {best:.2} ms on the card, median {middle:.2}, p95 {slow:.2} of {} pictures: {}", self.whole.len(), steps.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_work_on_the_card_does_not_count() {
        let mut times = Times::default();
        for it in 0..40 {
            let busy = if it % 2 == 0 { 9.0 } else { 0.0 };
            times.add(&[Timing { name: "light", ms: 3.0 + busy }, Timing { name: "light", ms: 1.0 }, Timing { name: "rain", ms: 0.01 }]);
        }
        times.add(&[]);
        let says = times.says();
        assert!(says.contains("4.01 ms on the card") && says.contains("light 4.00") && says.contains("40 pictures") && !says.contains("rain"), "{says}");
    }
}
