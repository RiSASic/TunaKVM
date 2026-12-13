use std::{
    fs::{File, OpenOptions},
    io,
    os::fd::AsRawFd,
};
unsafe extern "C" {
    fn tk_pen_setup(fd: i32) -> i32;
    fn tk_pen_send(
        fd: i32,
        x: i32,
        y: i32,
        p: i32,
        tx: i32,
        ty: i32,
        hover: i32,
        barrel: i32,
        rubber: i32,
    ) -> i32;
}
fn axes(x: f64, y: f64, p: f64, tx: f64, ty: f64, down: bool) -> [i32; 5] {
    [
        (x * 65535.).round() as i32,
        (y * 65535.).round() as i32,
        if !down {
            0
        } else {
            ((p * 4096.).round() as i32).max(1)
        },
        tx.round() as i32,
        ty.round() as i32,
    ]
}
#[derive(Default)]
pub(super) struct Pen(Option<File>);
impl Pen {
    pub(super) fn send(&mut self, frame: &tunakvm_protocol::input::InputFrame) -> io::Result<()> {
        use tunakvm_protocol::input::InputFrame::InputPen;
        let InputPen {
            x,
            y,
            pressure,
            tilt_x,
            tilt_y,
            hover,
            tip_down,
            buttons,
            eraser,
            ..
        } = *frame
        else {
            unreachable!()
        };
        let down = tip_down.unwrap_or(!hover && pressure > 0.);
        let hover = hover && !down;
        let [x, y, p, tx, ty] = axes(x, y, pressure, tilt_x, tilt_y, down);
        if self.0.is_none() {
            if !hover && p == 0 {
                return Ok(());
            }
            let file = OpenOptions::new().write(true).open("/dev/uinput")?;
            if unsafe { tk_pen_setup(file.as_raw_fd()) } < 0 {
                return Err(io::Error::last_os_error());
            }
            self.0 = Some(file);
        }
        let fd = self.0.as_ref().unwrap().as_raw_fd();
        if unsafe {
            tk_pen_send(
                fd,
                x,
                y,
                p,
                tx,
                ty,
                hover.into(),
                (buttons & 32 != 0).into(),
                eraser.into(),
            )
        } < 0
        {
            let error = io::Error::last_os_error();
            self.0 = None;
            return Err(error);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pressure_and_hover() {
        assert_eq!(axes(0., 0., 0., 0., 0., true)[2], 1);
        assert_eq!(
            axes(0., 1., 0.5, -90., 90., true),
            [0, 65535, 2048, -90, 90]
        );
        assert_eq!(axes(0., 0., 1., 0., 0., false)[2], 0);
        assert_eq!(axes(0., 0., 0.00001, 0., 0., true)[2], 1);
    }
}
