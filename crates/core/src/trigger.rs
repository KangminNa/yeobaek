//! 언제 두뇌를 부를지 정한다. 네 조건이 모두 맞을 때만 부른다:
//! 쌓인 무게 ≥ 기준, 타이핑이 멈춤, 직전 호출 뒤 대기 시간이 지남, 직전 호출 뒤 글이 넉넉히 달라짐.
//! 같은 입력이면 늘 같은 결정을 낸다(시간은 인자로 받는다).

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TriggerConfig {
    pub threshold: f32,
    /// 마지막 입력 뒤 이만큼 지나면 멈춘 것으로 본다
    pub idle_ms: u64,
    /// 직전 호출 뒤 이만큼은 다시 부르지 않는다
    pub cooldown_ms: u64,
    /// 직전 호출 뒤 사람이 쓴 글이 이만큼 달라져야 다시 부른다. 무게는 새 낱말만으로도 금방 차서,
    /// 이것이 없으면 첫 글을 쓰는 중에 하루 한도를 다 쓴다. 목적을 고쳤으면 보지 않는다
    pub new_chars: usize,
    /// N번에 한 번은 초점 밖(반론, 다른 관점)을 찾는다. 0이면 끔
    pub explore_every: u32,
}

impl Default for TriggerConfig {
    fn default() -> Self {
        Self {
            threshold: 5.0,
            idle_ms: 4_000,
            cooldown_ms: 45_000,
            new_chars: 150,
            explore_every: 5,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TriggerState {
    pub weight: f32,
    pub last_input_ms: Option<u64>,
    pub last_call_ms: Option<u64>,
    pub calls: u32,
    /// 사람이 쓴 글자 수: 지금과 직전 호출 때
    pub chars: usize,
    pub chars_at_call: usize,
    /// 직전 호출 뒤 목적을 고쳤다
    pub purpose_edited: bool,
}

impl TriggerState {
    pub fn add(&mut self, weight: f32) {
        self.weight += weight;
    }

    pub fn input(&mut self, at_ms: u64) {
        self.last_input_ms = Some(at_ms);
    }

    /// 두뇌를 불렀다. 무게를 비우고 호출 시각을 남긴다.
    pub fn fired(&mut self, at_ms: u64) {
        self.weight = 0.0;
        self.last_call_ms = Some(at_ms);
        self.chars_at_call = self.chars;
        self.purpose_edited = false;
        self.calls += 1;
    }
}

/// 아직 부르지 않는 이유
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    Weight,
    Idle,
    Cooldown,
    /// 새로 쓴 글이 적다
    Text,
}

/// 결정과 그 근거. 호출할 때마다 events에 남겨 "어느 기준에서 나온 카드가 채택됐나"를 비교한다.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Decision {
    pub send: bool,
    pub explore: bool,
    pub weight: f32,
    pub waiting_on: Vec<Gate>,
}

pub fn decide(cfg: &TriggerConfig, st: &TriggerState, now_ms: u64) -> Decision {
    let mut waiting_on = Vec::new();
    if st.weight < cfg.threshold {
        waiting_on.push(Gate::Weight);
    }
    let idle = st
        .last_input_ms
        .is_none_or(|t| now_ms.saturating_sub(t) >= cfg.idle_ms);
    if !idle {
        waiting_on.push(Gate::Idle);
    }
    let cooled = st
        .last_call_ms
        .is_none_or(|t| now_ms.saturating_sub(t) >= cfg.cooldown_ms);
    if !cooled {
        waiting_on.push(Gate::Cooldown);
    }
    if !st.purpose_edited && st.chars.abs_diff(st.chars_at_call) < cfg.new_chars {
        waiting_on.push(Gate::Text);
    }
    let send = waiting_on.is_empty();
    let explore = send && cfg.explore_every > 0 && (st.calls + 1).is_multiple_of(cfg.explore_every);
    Decision {
        send,
        explore,
        weight: st.weight,
        waiting_on,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> TriggerState {
        TriggerState {
            weight: 5.0,
            last_input_ms: Some(10_000),
            chars: 150,
            ..Default::default()
        }
    }

    #[test]
    fn waits_for_weight() {
        let st = TriggerState {
            weight: 4.5,
            ..ready()
        };
        let d = decide(&TriggerConfig::default(), &st, 20_000);
        assert!(!d.send);
        assert_eq!(d.waiting_on, vec![Gate::Weight]);
    }

    #[test]
    fn waits_while_typing() {
        let d = decide(&TriggerConfig::default(), &ready(), 13_999);
        assert_eq!(d.waiting_on, vec![Gate::Idle]);
        assert!(decide(&TriggerConfig::default(), &ready(), 14_000).send);
    }

    #[test]
    fn waits_for_cooldown() {
        let st = TriggerState {
            last_call_ms: Some(0),
            ..ready()
        };
        assert_eq!(
            decide(&TriggerConfig::default(), &st, 44_999).waiting_on,
            vec![Gate::Cooldown]
        );
        assert!(decide(&TriggerConfig::default(), &st, 45_000).send);
    }

    #[test]
    fn waits_for_new_text_unless_the_purpose_changed() {
        let cfg = TriggerConfig::default();
        let mut st = ready();
        st.fired(20_000);
        st.add(5.0);
        st.chars = 299;
        assert_eq!(decide(&cfg, &st, 90_000).waiting_on, vec![Gate::Text]);
        st.chars = 300;
        assert!(decide(&cfg, &st, 90_000).send);
        // 많이 지운 것도 달라진 것이다
        st.chars = 0;
        assert!(decide(&cfg, &st, 90_000).send);
        st.chars = 160;
        st.purpose_edited = true;
        assert!(decide(&cfg, &st, 90_000).send);
        st.fired(90_000);
        assert!(!st.purpose_edited);
    }

    #[test]
    fn every_fifth_call_explores() {
        let cfg = TriggerConfig::default();
        let mut st = ready();
        let mut explored = Vec::new();
        let mut now = 100_000;
        for _ in 0..10 {
            st.add(5.0);
            st.input(now);
            st.chars += cfg.new_chars;
            now += cfg.cooldown_ms;
            let d = decide(&cfg, &st, now);
            assert!(d.send);
            explored.push(d.explore);
            st.fired(now);
        }
        let hits: Vec<usize> = explored
            .iter()
            .enumerate()
            .filter(|(_, e)| **e)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(hits, vec![4, 9]);
    }

    #[test]
    fn same_input_same_decision() {
        let cfg = TriggerConfig::default();
        let st = ready();
        assert_eq!(decide(&cfg, &st, 20_000), decide(&cfg, &st, 20_000));
    }
}
