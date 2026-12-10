import gi,sys,struct,json,threading
from io import BytesIO
gi.require_version('Gtk','3.0')
from gi.repository import Gtk,Gdk,GdkPixbuf,GLib
clipboard=Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
def exact(n):
 data=b''
 while len(data)<n:
  part=sys.stdin.buffer.read(n-len(data))
  if not part: raise EOFError()
  data+=part
 return data
def worker():
 try:
  while True:
   n=struct.unpack('<I',exact(4))[0]
   if n>65536:break
   request=json.loads(exact(n));size=request.get('bytes',0)
   if size>16777216:break
   payload=exact(size);event=threading.Event();answer={}
   def execute():
    try:
     method=request['method']
     if method=='snapshot':
      text=clipboard.wait_for_text();image=clipboard.wait_for_image()
      if image:
       success,body=image.save_to_bufferv('png',[],[]);answer.update(mime='image/png',payload=bytes(body) if success else b'')
      else:answer.update(mime='text/plain',payload=(text or '').encode())
     elif method=='publish':
      if request['mime']=='text/plain':clipboard.set_text(payload.decode(),-1)
      elif request['mime']=='image/png':
       loader=GdkPixbuf.PixbufLoader.new_with_type('png');loader.write(payload);loader.close();clipboard.set_image(loader.get_pixbuf())
      else:raise ValueError('unsupported clipboard MIME')
      answer['payload']=b''
     else:raise ValueError('unknown method')
    except Exception as error:answer['error']=str(error)
    finally:event.set()
    return False
   GLib.idle_add(execute)
   if not event.wait(5):break
   body=answer.pop('payload',b'');answer['bytes']=len(body);metadata=json.dumps(answer).encode();sys.stdout.buffer.write(struct.pack('<I',len(metadata))+metadata+body);sys.stdout.buffer.flush()
 except (EOFError,BrokenPipeError):pass
 finally:GLib.idle_add(Gtk.main_quit)
threading.Thread(target=worker,daemon=True).start();Gtk.main()
