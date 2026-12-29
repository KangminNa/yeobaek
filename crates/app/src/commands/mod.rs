//! 화면이 부르는 Tauri 명령. 여기서는 잠그고, 부르고, 돌려주기만 한다. 하는 일은 `session`, `block`, `setup` 같은 모듈에 있다.

pub(crate) mod asking;
pub(crate) mod auto;
pub(crate) mod blocks;
pub(crate) mod close;
pub(crate) mod doc;
pub(crate) mod library;
pub(crate) mod publish;
pub(crate) mod settings;
pub(crate) mod sources;
