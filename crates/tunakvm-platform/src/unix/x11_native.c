#include <X11/Xlib.h>
#include <X11/XKBlib.h>
#include <X11/keysym.h>
#include <dlfcn.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
typedef struct {Display*d;Window root;void*lib;int(*key)(Display*,unsigned int,Bool,unsigned long);int(*button)(Display*,unsigned int,Bool,unsigned long);int(*motion)(Display*,int,int,int,unsigned long);unsigned char injected[256];unsigned buttons;} TK;
void* tk_open(void){XInitThreads();TK*t=calloc(1,sizeof(TK));t->d=XOpenDisplay(NULL);t->lib=dlopen("libXtst.so.6",RTLD_NOW);if(!t->d||!t->lib){if(t->d)XCloseDisplay(t->d);if(t->lib)dlclose(t->lib);free(t);return NULL;}t->root=DefaultRootWindow(t->d);t->key=dlsym(t->lib,"XTestFakeKeyEvent");t->button=dlsym(t->lib,"XTestFakeButtonEvent");t->motion=dlsym(t->lib,"XTestFakeMotionEvent");if(!t->key||!t->button||!t->motion){XCloseDisplay(t->d);dlclose(t->lib);free(t);return NULL;}return t;}
int tk_poll(void*p,unsigned char*keys,int*x,int*y,unsigned*mask){TK*t=p;Window r,c;int a,b;XQueryKeymap(t->d,(char*)keys);return XQueryPointer(t->d,t->root,&r,&c,x,y,&a,&b,mask);}
unsigned tk_code(void*p,unsigned long sym){return XKeysymToKeycode(((TK*)p)->d,sym);}
unsigned long tk_sym(void*p,unsigned code){return XkbKeycodeToKeysym(((TK*)p)->d,code,0,0);}
int tk_place(void*p,int x,int y){TK*t=p;int r=t->motion(t->d,-1,x,y,0);XFlush(t->d);return r;}
int tk_grab(void*p,int active){TK*t=p;if(active){int a=XGrabKeyboard(t->d,t->root,False,GrabModeAsync,GrabModeAsync,CurrentTime);int b=XGrabPointer(t->d,t->root,False,PointerMotionMask|ButtonPressMask|ButtonReleaseMask,GrabModeAsync,GrabModeAsync,t->root,None,CurrentTime);if(a||b){XUngrabKeyboard(t->d,CurrentTime);XUngrabPointer(t->d,CurrentTime);return 0;}}else{XUngrabKeyboard(t->d,CurrentTime);XUngrabPointer(t->d,CurrentTime);}XFlush(t->d);return 1;}
int tk_key(void*p,unsigned code,int down){TK*t=p;if(code>255||!code)return 0;int r=t->key(t->d,code,down,0);t->injected[code]=down;XFlush(t->d);return r;}
int tk_button(void*p,unsigned button,int down){TK*t=p;if(!button||button>9)return 0;int r=t->button(t->d,button,down,0);if(down)t->buttons|=1u<<button;else t->buttons&=~(1u<<button);XFlush(t->d);return r;}
int tk_unicode(void*p,unsigned codepoint){TK*t=p;KeySym sym=codepoint<256?codepoint:0x01000000|codepoint;KeyCode code=XKeysymToKeycode(t->d,sym);KeySym*old=NULL;int count=0,min,max;if(!code){XDisplayKeycodes(t->d,&min,&max);code=max;old=XGetKeyboardMapping(t->d,code,1,&count);XChangeKeyboardMapping(t->d,code,1,&sym,1);XSync(t->d,False);}t->key(t->d,code,True,0);t->key(t->d,code,False,0);XSync(t->d,False);if(old){XChangeKeyboardMapping(t->d,code,count,old,1);XFree(old);XSync(t->d,False);}return 1;}
void tk_release(void*p){TK*t=p;for(int i=1;i<256;i++)if(t->injected[i]){t->key(t->d,i,False,0);t->injected[i]=0;}for(int i=1;i<=9;i++)if(t->buttons&(1u<<i))t->button(t->d,i,False,0);t->buttons=0;tk_grab(p,0);XFlush(t->d);}
void tk_close(void*p){if(!p)return;TK*t=p;tk_release(t);XCloseDisplay(t->d);dlclose(t->lib);free(t);}

void tk_injected(void*p,unsigned*keys,unsigned*buttons){TK*t=p;*keys=0;for(int i=0;i<256;i++)*keys+=t->injected[i]!=0;*buttons=((t->buttons>>1)&1)|(((t->buttons>>3)&1)<<1)|(((t->buttons>>2)&1)<<2)|(((t->buttons>>8)&1)<<3)|(((t->buttons>>9)&1)<<4);}
void tk_wheel(void*p,int*vertical,int*horizontal){TK*t=p;*vertical=0;*horizontal=0;while(XPending(t->d)){XEvent event;XNextEvent(t->d,&event);if(event.type==ButtonPress){switch(event.xbutton.button){case 4:*vertical+=120;break;case 5:*vertical-=120;break;case 6:*horizontal-=120;break;case 7:*horizontal+=120;break;}}}}
#include <X11/Xresource.h>
unsigned tk_dpi(void*p){TK*t=p;char*resources=XResourceManagerString(t->d);if(resources){XrmInitialize();XrmDatabase database=XrmGetStringDatabase(resources);char*type=NULL;XrmValue value;if(database&&XrmGetResource(database,"Xft.dpi","Xft.Dpi",&type,&value)&&value.addr){double dpi=strtod(value.addr,NULL);XrmDestroyDatabase(database);if(dpi>=48&&dpi<=768)return(unsigned)(dpi+0.5);}else if(database)XrmDestroyDatabase(database);}int mm=DisplayWidthMM(t->d,DefaultScreen(t->d));if(mm<=0)return 0;return(unsigned)(DisplayWidth(t->d,DefaultScreen(t->d))*25.4/mm+0.5);}
