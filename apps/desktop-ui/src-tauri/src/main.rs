// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref()==Some("--observe-exit") {
        observe();
        return
    }
    tunakvm_desktop_ui_lib::run()
}

#[cfg(windows)]
fn observe(){
    use std::io::Write;
    #[link(name="kernel32")]
    extern "system" {
        fn OpenProcess(access:u32,inherit:i32,pid:u32)->isize;
        fn WaitForSingleObject(h:isize,ms:u32)->u32;
        fn GetProcessTimes(h:isize,created:*mut u64,exit:*mut u64,k:*mut u64,u:*mut u64)->i32;
        fn GetExitCodeProcess(h:isize,exit:*mut u32)->i32;
        fn CloseHandle(h:isize)->i32;
    }
    let Some(pid)=std::env::args().nth(2).and_then(|x|x.parse::<u32>().ok()) else{return};
    let Some(start)=std::env::args().nth(3).and_then(|x|x.parse::<u64>().ok()) else{return};
    let mut end=0;
    let mut code=0u32;
    unsafe {
        let h=OpenProcess(0x101000,0,pid);
        if h==0{return}
        let ok=WaitForSingleObject(h,3000)==0 && GetProcessTimes(h,&mut 0,&mut end,&mut 0,&mut 0)!=0;
        GetExitCodeProcess(h,&mut code);
        CloseHandle(h);
        if !ok{return}
    }
    let elapsed_ms=(end/10000).saturating_sub(11644473600000).saturating_sub(start);
    if let Some(dir)=std::env::var_os("LOCALAPPDATA"){
        let file=std::path::PathBuf::from(dir).join("TunaKVM/Diagnostics/tray-exit.jsonl");
        if let Ok(mut f)=std::fs::OpenOptions::new().append(true).create(true).open(file){
            let _=writeln!(f,"{}",serde_json::json!({"pid":pid,"click_ms":start,"elapsed_ms":elapsed_ms,"exit_code":code}));
        }
    }
}
