#include <linux/uinput.h>
#include <unistd.h>
#include <errno.h>

int tk_pen_setup(int fd) {
    const int keys[] = {BTN_TOOL_PEN, BTN_TOOL_RUBBER, BTN_TOUCH, BTN_STYLUS};
    const struct uinput_abs_setup axes[] = {
        { .code=ABS_X, .absinfo={.maximum=65535,.resolution=256} },
        { .code=ABS_Y, .absinfo={.maximum=65535,.resolution=256} },
        { .code=ABS_PRESSURE, .absinfo={.maximum=4096} },
        { .code=ABS_TILT_X, .absinfo={.minimum=-90,.maximum=90} },
        { .code=ABS_TILT_Y, .absinfo={.minimum=-90,.maximum=90} }
    };
    if (ioctl(fd, UI_SET_EVBIT, EV_KEY)<0 || ioctl(fd, UI_SET_EVBIT, EV_ABS)<0) return -1;
    for (unsigned i=0;i<sizeof(keys)/sizeof(*keys);i++)
        if (ioctl(fd,UI_SET_KEYBIT,keys[i])<0) return -1;
    for (unsigned i=0;i<sizeof(axes)/sizeof(*axes);i++)
        if (ioctl(fd,UI_SET_ABSBIT,axes[i].code)<0 ||
            ioctl(fd,UI_ABS_SETUP,&axes[i])<0) return -1;
    struct uinput_setup setup = {.id={.bustype=BUS_VIRTUAL,.version=1},.name="TunaKVM Pen"};
    if (ioctl(fd,UI_DEV_SETUP,&setup)<0) return -1;
    return ioctl(fd,UI_DEV_CREATE);
}

int tk_pen_send(int fd, int x,int y,int pressure,int tx,int ty,int hover,int barrel,int rubber) {
    int near = hover || pressure>0;
    struct input_event events[] = {
        {.type=EV_KEY,.code=BTN_TOUCH,.value=pressure>0},
        {.type=EV_KEY,.code=BTN_TOOL_PEN,.value=near && !rubber},
        {.type=EV_KEY,.code=BTN_TOOL_RUBBER,.value=near && rubber},
        {.type=EV_KEY,.code=BTN_STYLUS,.value=near && barrel},
        {.type=EV_ABS,.code=ABS_X,.value=x},
        {.type=EV_ABS,.code=ABS_Y,.value=y},
        {.type=EV_ABS,.code=ABS_PRESSURE,.value=pressure},
        {.type=EV_ABS,.code=ABS_TILT_X,.value=tx},
        {.type=EV_ABS,.code=ABS_TILT_Y,.value=ty},
        {.type=EV_SYN,.code=SYN_REPORT}
    };
    ssize_t n = write(fd,events,sizeof(events));
    if (n == sizeof(events)) return 0;
    if (n >= 0) errno = EIO;
    return -1;
}
