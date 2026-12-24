//! Ordinary interactive desktop only. Called from the ordered injection worker.
use super::*;
pub(super) trait DesktopInjector {
    fn ensure_available(&self)->Result<()>;
    fn deliver(&self, packet:&Packet, bounds:Option<[i32;4]>)->Result<()>;
    fn clear_owned(&self)->Result<()>;
}
impl DesktopInjector for Native {
    fn ensure_available(&self)->Result<()> {
        anyhow::ensure!(!self.secure_desktop_active(),"secure desktop active");
        check_integrity().inspect_err(|_|tracing::warn!(event="input_denied",reason="foreground_integrity"))
    }
    fn deliver(&self, packet:&Packet,bounds:Option<[i32;4]>)->Result<()> {
        if let Packet::Wheel{vertical,horizontal}=*packet {
            if vertical!=0 && horizontal!=0 {
                self.inject(&Packet::Wheel{vertical,horizontal:0})?;
                return self.inject(&Packet::Wheel{vertical:0,horizontal});
            }
        }
        match bounds {
            Some(rect)=>self.inject_in_display(packet,rect)?,
            None=>self.inject(packet)?,
        }
        if matches!(packet,Packet::Motion{dx,dy} if *dx!=0 || *dy!=0) {
            static LAST:AtomicU64=AtomicU64::new(0);
            let now=self.safety.now();
            if now.saturating_sub(LAST.load(Ordering::Relaxed))>1000000 {
                LAST.store(now,Ordering::Relaxed);
                let mut info=CURSORINFO{cbSize:std::mem::size_of::<CURSORINFO>() as u32,..Default::default()};
                if unsafe{GetCursorInfo(&mut info)}.is_ok(){
                    tracing::info!(event="input_cursor",visible=info.flags.0 & CURSOR_SHOWING.0 != 0);
                }
            }
        }
        Ok(())
    }
    fn clear_owned(&self)->Result<()> {self.release()}
}
