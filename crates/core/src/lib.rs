//! 판단하는 코드. 네트워크, 파일, 시계를 모른다.
//! 시간은 늘 인자(`now_ms`)로 받는다. 그래서 정책을 모델 없이, 시계 없이 시험할 수 있다.

pub mod card;
pub mod claim;
pub mod doc;
pub mod edit;
pub mod guard;
pub mod keyword;
pub mod now;
pub mod predict;
pub mod provenance;
pub mod purpose;
pub mod signal;
pub mod text;
pub mod trigger;
