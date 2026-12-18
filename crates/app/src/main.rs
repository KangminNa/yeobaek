// 윈도에서 배포판을 띄울 때 콘솔 창을 열지 않는다
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    yeobaek_app::run()
}
