//! 시험용 두뇌. 네트워크 없이 흐름을 시험한다.
//! 일부러 초안에서 가장 긴 문장을 되풀이하는 항목을 하나 섞는다. 차단 함수가 그것을 막는지 매번 확인한다.

use yeobaek_core::guard::{Item, ItemKind};
use yeobaek_core::text::{char_len, sentences};

use crate::{AskRequest, Brain, BrainError, CollectPacket, Reply, Usage};

#[derive(Debug, Default)]
pub struct MockBrain {
    pub calls: u32,
}

impl Brain for MockBrain {
    fn name(&self) -> &str {
        "mock"
    }

    fn model(&self) -> &str {
        "echo"
    }

    fn collect(&mut self, packet: &CollectPacket) -> Result<Reply, BrainError> {
        self.calls += 1;
        Ok(reply(items_for(&packet.recent.join("\n\n"))))
    }

    fn ask(&mut self, req: &AskRequest) -> Result<Reply, BrainError> {
        self.calls += 1;
        Ok(reply(items_for(&req.draft)))
    }
}

/// 시험용 두뇌도 사용량을 낸다(입력 10, 출력 5). 프록시의 기록 흐름을 네트워크 없이 시험하려고
fn reply(items: Vec<Item>) -> Reply {
    Reply {
        items,
        usage: Usage {
            input: 10,
            output: 5,
            ..Default::default()
        },
    }
}

fn items_for(draft: &str) -> Vec<Item> {
    let mut items = vec![
        Item {
            kind: ItemKind::Gap,
            text: "이 문단의 주장을 받치는 수치가 아직 없습니다. 어떤 자료에서 가져올지 정해야 합니다.".into(),
        },
        Item {
            kind: ItemKind::Check,
            text: "용어 정의가 앞 절과 같은지 확인하세요.".into(),
        },
    ];
    if let Some(longest) = sentences(draft).into_iter().max_by_key(|s| char_len(s)) {
        items.push(Item {
            kind: ItemKind::Info,
            text: format!("{longest} 이렇게 정리할 수 있습니다."),
        });
    }
    items
}
