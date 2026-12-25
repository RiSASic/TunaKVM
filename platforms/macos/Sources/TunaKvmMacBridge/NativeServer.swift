import Foundation
import AppKit
import ApplicationServices
import AVFoundation
import ScreenCaptureKit
import VideoToolbox
import Darwin

private let injectedTag:Int64=0x54554e414b564d
private func exactRead(_ fd:Int32,_ count:Int)->Data? {var data=Data(count:count);var done=0;while done<count{let n=data.withUnsafeMutableBytes{Darwin.read(fd,$0.baseAddress!.advanced(by:done),count-done)};if n<=0{return nil};done+=n};return data}
private func writePacket(_ fd:Int32,_ data:Data)->Bool{var size=UInt32(data.count).littleEndian;let packet=withUnsafeBytes(of:&size){Data($0)}+data;return packet.withUnsafeBytes{p in var done=0;while done<p.count{let n=Darwin.write(fd,p.baseAddress!.advanced(by:done),p.count-done);if n<=0{return false};done+=n};return true}}
private func jsonData(_ value:Any)->Data{(try? JSONSerialization.data(withJSONObject:value)) ?? Data()}
private let macCodes:[UInt16:CGKeyCode]=[0x41:0,0x42:11,0x43:8,0x44:2,0x45:14,0x46:3,0x47:5,0x48:4,0x49:34,0x4a:38,0x4b:40,0x4c:37,0x4d:46,0x4e:45,0x4f:31,0x50:35,0x51:12,0x52:15,0x53:1,0x54:17,0x55:32,0x56:9,0x57:13,0x58:7,0x59:16,0x5a:6,0x30:29,0x31:18,0x32:19,0x33:20,0x34:21,0x35:23,0x36:22,0x37:26,0x38:28,0x39:25,0x0d:36,0x1b:53,0x08:51,0x09:48,0x20:49,0x25:123,0x26:126,0x27:124,0x28:125,0xa2:59,0xa3:62,0xa0:56,0xa1:60,0xa4:58,0xa5:61,0x5b:55,0x5c:54,0xba:41,0xbb:24,0xbc:43,0xbd:27,0xbe:47,0xbf:44,0xc0:50,0xdb:33,0xdc:42,0xdd:30,0xde:39,0x70:122,0x71:120,0x72:99,0x73:118,0x74:96,0x75:97,0x76:98,0x77:100,0x78:101,0x79:109,0x7a:103,0x7b:111]
private func smartCode(_ vk:UInt16,_ smart:Bool)->CGKeyCode?{let mapped:UInt16=smart ? ([0xa2:UInt16(0x5b),0xa3:0x5c,0x11:0x5b,0x5b:0xa2,0x5c:0xa3][vk] ?? vk):vk;return macCodes[mapped]}
private func hidVK(_ usage:Int)->UInt16?{switch usage{case 4...29:return UInt16(0x41+usage-4);case 30...38:return UInt16(0x31+usage-30);case 39:return 0x30;case 40:return 0x0d;case 41:return 0x1b;case 42:return 8;case 43:return 9;case 44:return 0x20;case 45:return 0xbd;case 46:return 0xbb;case 58...69:return UInt16(0x70+usage-58);case 79:return 0x27;case 80:return 0x25;case 81:return 0x28;case 82:return 0x26;case 224...231:return [0xa2,0xa0,0xa4,0x5b,0xa3,0xa1,0xa5,0x5c][usage-224];default:return nil}}
final class NativeServer {
 let clipboard=ClipboardBridge();let audio=AudioBridge();var audioFD:Int32 = -1
 let socketPath:String;let deadline:Date;let owner:pid_t
 let lock=NSRecursiveLock();let ioQueue=DispatchQueue(label:"TunaKVM.events")
 var eventFD:Int32 = -1;var videoFD:[UInt64:Int32]=[:];var captures:[UInt64:Capture]=[:];var sinks:[UInt64:VideoSink]=[:]
 var tap:CFMachPort?;var forwarding=false;var latched=false;var smart=true;var pressed=Set<CGKeyCode>();var buttons=Set<Int>();var penDown=false;var injected:UInt64=0;var edges=["right"];var edgeAt:Date?;var edgeSide="";var edgePoint:CGPoint = .zero;var edgeReturning=false;var edgePushAccum=0.0;var lastEdge=Date.distantPast
 init(path: String, seconds: Double?, owner: pid_t) {
  socketPath = path
  deadline = seconds.map { Date().addingTimeInterval($0) } ?? .distantFuture
  self.owner = owner
 }
 var lastFlags:CGEventFlags = []
 var generation:UInt64 = 0
 var scrollX = 0.0, scrollY = 0.0
 private let slots = DispatchSemaphore(value: 512)
 func emit(_ event:[String:Any]) {
  lock.lock()
  defer { lock.unlock() }
  guard eventFD >= 0 else { forwarding = false; return }
  guard slots.wait(timeout: .now()) == .success else {
   forwarding = false
   shutdown(eventFD, SHUT_RDWR)
   return
  }
  var frame = event
  frame["generation"] = generation
  let data = jsonData(frame)
  let fd = dup(eventFD)
  guard fd >= 0 else { slots.signal(); forwarding = false; return }
  ioQueue.async { [self] in
   defer { close(fd); slots.signal() }
   if !writePacket(fd,data) { shutdown(fd, SHUT_RDWR) }
  }
 }
 func flags()->CGEventFlags{var value:CGEventFlags=[];for code in pressed{switch code{case 55,54:value.insert(.maskCommand);case 59,62:value.insert(.maskControl);case 56,60:value.insert(.maskShift);case 58,61:value.insert(.maskAlternate);default:break}};return value}
 func key(_ code:CGKeyCode,_ down:Bool){if down{pressed.insert(code)}else{pressed.remove(code)};let e=CGEvent(keyboardEventSource:nil,virtualKey:code,keyDown:down);e?.flags=flags();e?.setIntegerValueField(.eventSourceUserData,value:injectedTag);e?.post(tap:.cghidEventTap);injected+=1}
 func release(){lock.lock();defer{lock.unlock()};forwarding=false;for code in Array(pressed){key(code,false)};for button in Array(buttons){mouseButton(button,false)};buttons.removeAll();if penDown{penDown=false;mouseButton(0,false)}}
 func emergency(){release();Task{await self.stopAll()};emit(["event":"emergency"])}
 func mouseButton(_ button:Int,_ down:Bool){guard (0...4).contains(button) else{return};let mapping:[CGMouseButton]=[.left,.right,.center];let b=button<3 ? mapping[button]:CGMouseButton(rawValue:UInt32(button))!;let type:CGEventType=button==0 ? (down ? .leftMouseDown:.leftMouseUp):button==1 ? (down ? .rightMouseDown:.rightMouseUp):(down ? .otherMouseDown:.otherMouseUp);let e=CGEvent(mouseEventSource:nil,mouseType:type,mouseCursorPosition:CGEvent(source:nil)?.location ?? .zero,mouseButton:b);e?.setIntegerValueField(.eventSourceUserData,value:injectedTag);e?.post(tap:.cghidEventTap);if down{buttons.insert(button)}else{buttons.remove(button)};injected+=1}
 func place(_ x:Double,_ y:Double){let e=CGEvent(mouseEventSource:nil,mouseType:buttons.contains(0) ? .leftMouseDragged:.mouseMoved,mouseCursorPosition:CGPoint(x:x,y:y),mouseButton:.left);e?.setIntegerValueField(.eventSourceUserData,value:injectedTag);e?.post(tap:.cghidEventTap);injected+=1}
 func injectPacket(_ p:[String:Any])throws{guard AXIsProcessTrusted(),!latched else{throw NSError(domain:"input permission missing or emergency latch",code:1)};lock.lock();defer{lock.unlock()};switch p["kind"] as? String{
 case "key":guard let vk=p["vk"] as? UInt16,let code=smartCode(vk,smart) else{throw NSError(domain:"unmapped key",code:2)};key(code,p["down"] as? Bool ?? false)
 case "button":mouseButton(p["button"] as? Int ?? 0,p["down"] as? Bool ?? false)
 case "motion":let current=CGEvent(source:nil)?.location ?? .zero;place(current.x+(p["dx"] as? Double ?? 0),current.y+(p["dy"] as? Double ?? 0))
 case "wheel":let e=CGEvent(scrollWheelEvent2Source:nil,units:.pixel,wheelCount:2,wheel1:Int32(p["vertical"] as? Int ?? 0),wheel2:Int32(p["horizontal"] as? Int ?? 0),wheel3:0);e?.setIntegerValueField(.eventSourceUserData,value:injectedTag);e?.post(tap:.cghidEventTap);injected+=1
 default:throw NSError(domain:"unknown packet",code:3)}}
 func injectFrame(_ p:[String:Any])throws{guard AXIsProcessTrusted(),!latched else{throw NSError(domain:"input permission missing or emergency latch",code:1)};switch p["type"] as? String{
 case "INPUT_TEXT":for scalar in (p["commit_text"] as? String ?? "").unicodeScalars{let text=Array(String(scalar).utf16);for down in [true,false]{let e=CGEvent(keyboardEventSource:nil,virtualKey:0,keyDown:down);text.withUnsafeBufferPointer{e?.keyboardSetUnicodeString(stringLength:text.count,unicodeString:$0.baseAddress!)};e?.setIntegerValueField(.eventSourceUserData,value:injectedTag);e?.post(tap:.cghidEventTap)}}
 case "INPUT_KEY":
  guard let usage=p["usage"] as? Int,let vk=hidVK(usage),let code=smartCode(vk,p["mapping"] as? String != "raw") else{throw NSError(domain:"unmapped HID usage",code:4)}
  let down = p["down"] as? Bool ?? false
  let mods = p["modifiers"] as? Int ?? 0
  let modCodes:[CGKeyCode] = [
   ((mods & 0x11) != 0) ? 59 : nil,
   ((mods & 0x22) != 0) ? 56 : nil,
   ((mods & 0x44) != 0) ? 58 : nil,
   ((mods & 0x88) != 0) ? 55 : nil,
  ].compactMap{$0}
  if down { for mc in modCodes { key(mc, true) } }
  key(code, down)
  if !down { for mc in modCodes.reversed() { key(mc, false) } }
 case "INPUT_POINTER":
  let current=CGEvent(source:nil)?.location ?? .zero
  if let absolute=p["absolute"] as? [Double],absolute.count==2{let rect=NSScreen.screens.map{$0.frame}.reduce(CGRect.null){$0.union($1)};place(rect.minX+absolute[0]*rect.width,rect.minY+absolute[1]*rect.height)}
  else if let dx=p["dx"] as? Double, let dy=p["dy"] as? Double, (dx != 0 || dy != 0) {place(current.x+dx,current.y+dy)}
  if let mask=p["buttons"] as? Int {
   for idx in 0..<3 {
    let want = (mask & (1 << idx)) != 0
    if want != buttons.contains(idx) { mouseButton(idx, want) }
   }
  }
  if let wheel=p["wheel"] as? [Double], wheel.count==2 {
   let wx = Int32((wheel[0] * 10.0).rounded())
   let wy = Int32((wheel[1] * 10.0).rounded())
   if wx != 0 || wy != 0 {
    let e=CGEvent(scrollWheelEvent2Source:nil,units:.pixel,wheelCount:2,wheel1:wy,wheel2:wx,wheel3:0)
    e?.setIntegerValueField(.eventSourceUserData,value:injectedTag)
    e?.post(tap:.cghidEventTap)
    injected+=1
   }
  }
 case "INPUT_PEN":
  let rect=NSScreen.screens.map{$0.frame}.reduce(CGRect.null){$0.union($1)}
  let nx=min(max(p["x"] as? Double ?? 0,0),1);let ny=min(max(p["y"] as? Double ?? 0,0),1)
  let pt=CGPoint(x:rect.minX+nx*rect.width,y:rect.minY+ny*rect.height)
  let pressure=min(max(p["pressure"] as? Double ?? 0,0),1)
  let contact=(p["tip_down"] as? Bool) ?? (pressure>0.001)
  let mtype:CGEventType
  if !penDown && contact { mtype = .leftMouseDown; penDown = true }
  else if penDown && contact { mtype = .leftMouseDragged }
  else if penDown && !contact { mtype = .leftMouseUp; penDown = false }
  else { mtype = .mouseMoved }
  if let e=CGEvent(mouseEventSource:nil,mouseType:mtype,mouseCursorPosition:pt,mouseButton:.left) {
   e.setIntegerValueField(.mouseEventSubtype,value:Int64(CGEventMouseSubtype.tabletPoint.rawValue))
   e.setDoubleValueField(.mouseEventPressure,value:contact ? pressure : 0)
   e.setDoubleValueField(.tabletEventPointPressure,value:contact ? pressure : 0)
   e.setDoubleValueField(.tabletEventTiltX,value:min(max((p["tilt_x"] as? Double ?? 0)/90.0,-1),1))
   e.setDoubleValueField(.tabletEventTiltY,value:min(max((p["tilt_y"] as? Double ?? 0)/90.0,-1),1))
   e.setDoubleValueField(.tabletEventRotation,value:p["rotation"] as? Double ?? 0)
   e.setIntegerValueField(.eventSourceUserData,value:injectedTag)
   e.post(tap:.cghidEventTap)
   injected+=1
  }
 case "INPUT_RELEASE_ALL":release()
 default:throw NSError(domain:"unsupported input frame type",code:5)}}
 func topology()->[[String:Any]]{var ids=[CGDirectDisplayID](repeating:0,count:64);var count:UInt32=0;CGGetActiveDisplayList(64,&ids,&count);return ids.prefix(Int(count)).map{id in let rect=CGDisplayBounds(id);let width=CGDisplayPixelsWide(id);let height=CGDisplayPixelsHigh(id);let mode=CGDisplayCopyDisplayMode(id);let rate=mode?.refreshRate ?? 60;return ["name":String(id),"rect":[Int(rect.minX),Int(rect.minY),Int(rect.maxX),Int(rect.maxY)],"physical":[width,height],"dpi":[Int(96*Double(width)/rect.width),Int(96*Double(height)/rect.height)],"primary":CGDisplayIsMain(id) != 0,"refresh_hz":Int(rate>0 ? rate.rounded():60)]}}
 // The tap and screen-change notification are both delivered on the main run loop.
 private var desktopBounds = CGRect.null
 private var screenObserver: NSObjectProtocol?
 private func edgeSideAt(_ point: CGPoint, in rect: CGRect) -> String {
  if rect.isEmpty { return "" }
  if point.x <= rect.minX + 1.5 { return "left" }
  if point.x >= rect.maxX - 2.0 { return "right" }
  if point.y <= rect.minY + 1.5 { return "top" }
  if point.y >= rect.maxY - 2.0 { return "bottom" }
  return ""
 }
 private func edgeFraction(_ side: String, _ point: CGPoint, in rect: CGRect) -> Double {
  let raw = (side == "left" || side == "right")
   ? (point.y - rect.minY) / max(rect.height, 1)
   : (point.x - rect.minX) / max(rect.width, 1)
  return min(max(raw, 0.0), 1.0)
 }
 private func clearEdgeLocked() {
  edgeSide = ""
  edgeAt = nil
  edgeReturning = false
  edgePushAccum = 0
 }
 private func checkEdgeDwell() {
  lock.lock()
  let side = edgeSide
  let since = edgeAt
  let returning = edgeReturning
  let activeEdges = edges
  let isFwd = forwarding
  let isLatched = latched
  let rect = desktopBounds
  let last = lastEdge
  lock.unlock()
  guard !side.isEmpty, let since = since, !isLatched, !rect.isEmpty, activeEdges.contains(side) else { return }
  if !returning && isFwd { lock.lock(); clearEdgeLocked(); lock.unlock(); return }
  guard let loc = CGEvent(source: nil)?.location else { return }
  if edgeSideAt(loc, in: rect) != side {
   lock.lock(); clearEdgeLocked(); lock.unlock()
   return
  }
  let now = Date()
  let dwell = returning ? 0.12 : 0.15
  let cooldown = returning ? 0.6 : 0.8
  if now.timeIntervalSince(since) >= dwell && now.timeIntervalSince(last) >= cooldown {
   lock.lock()
   lastEdge = now
   clearEdgeLocked()
   lock.unlock()
   var ev: [String: Any] = ["event": "edge", "side": side, "fraction": edgeFraction(side, loc, in: rect)]
   if returning { ev["returning"] = true }
   emit(ev)
  }
 }
 private func updateBounds() {
  var ids = [CGDirectDisplayID](repeating: 0, count: 64)
  var count: UInt32 = 0
  guard CGGetActiveDisplayList(64, &ids, &count) == .success else { return }
  desktopBounds = ids.prefix(Int(count)).reduce(CGRect.null) { $0.union(CGDisplayBounds($1)) }
  lock.lock(); clearEdgeLocked(); lock.unlock()
 }
 func installTap(){guard tap==nil,CGPreflightListenEventAccess(),AXIsProcessTrusted() else{return};let types:[CGEventType]=[.keyDown,.keyUp,.flagsChanged,.mouseMoved,.leftMouseDragged,.rightMouseDragged,.otherMouseDragged,.leftMouseDown,.leftMouseUp,.rightMouseDown,.rightMouseUp,.otherMouseDown,.otherMouseUp,.scrollWheel];let mask=types.reduce(CGEventMask(0)){$0|1<<$1.rawValue};tap=CGEvent.tapCreate(tap:.cgSessionEventTap,place:.headInsertEventTap,options:.defaultTap,eventsOfInterest:mask,callback:{_,type,event,ref in guard let ref=ref else{return Unmanaged.passUnretained(event)};return Unmanaged<NativeServer>.fromOpaque(ref).takeUnretainedValue().event(type,event)},userInfo:Unmanaged.passUnretained(self).toOpaque());if let tap=tap{let source=CFMachPortCreateRunLoopSource(kCFAllocatorDefault,tap,0);CFRunLoopAddSource(CFRunLoopGetMain(),source,.commonModes);CGEvent.tapEnable(tap:tap,enable:true)}}
 func event(_ type:CGEventType,_ e:CGEvent)->Unmanaged<CGEvent>?{
  if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput{release();emit(["event":"alive","ready":false]);if let tap=tap{CGEvent.tapEnable(tap:tap,enable:true)};return Unmanaged.passUnretained(e)}
  let own = e.getIntegerValueField(.eventSourceUserData) == injectedTag
  if !own && e.getIntegerValueField(.eventSourceUnixProcessID) > 0 {
   return Unmanaged.passUnretained(e)
  }
  let code=CGKeyCode(truncatingIfNeeded:e.getIntegerValueField(.keyboardEventKeycode));if !own && type == .keyDown&&code==111&&e.flags.contains(.maskControl)&&e.flags.contains(.maskAlternate){emergency();return nil}
  if own{
   if type == .mouseMoved {
    lock.lock();let isFwd=forwarding;let isLatched=latched;let activeEdges=edges;lock.unlock()
    if !isFwd && !isLatched && !desktopBounds.isEmpty {
     let rect=desktopBounds
     let point=e.location
     let side=edgeSideAt(point, in: rect)
     if activeEdges.contains(side){
      lock.lock()
      if edgeSide != side || !edgeReturning { edgeSide=side; edgeAt=Date(); edgeReturning=true; edgePushAccum=0 }
      edgePoint = point
      if Date().timeIntervalSince(edgeAt ?? Date())>=0.12 && Date().timeIntervalSince(lastEdge)>=0.6 {
       lastEdge=Date(); clearEdgeLocked()
       let frac = edgeFraction(side, point, in: rect)
       lock.unlock()
       emit(["event":"edge","returning":true,"side":side,"fraction":frac])
      } else { lock.unlock() }
     } else { lock.lock(); clearEdgeLocked(); lock.unlock() }
    }
   }
   return Unmanaged.passUnretained(e)
  }
  lock.lock();defer{lock.unlock()};if latched{return Unmanaged.passUnretained(e)}
  if !forwarding{
   if type == .mouseMoved && !desktopBounds.isEmpty {
    let rect=desktopBounds
    let point=e.location
    let side=edgeSideAt(point, in: rect)
    if edges.contains(side){
     if edgeSide != side || edgeReturning { edgeSide=side; edgeAt=Date(); edgeReturning=false; edgePushAccum=0 }
     edgePoint = point
     let dx = Double(e.getIntegerValueField(.mouseEventDeltaX))
     let dy = Double(e.getIntegerValueField(.mouseEventDeltaY))
     let push = side=="left" ? max(-dx, 0) : side=="right" ? max(dx, 0) : side=="top" ? max(-dy, 0) : max(dy, 0)
     edgePushAccum += push
     let elapsed = Date().timeIntervalSince(edgeAt ?? Date())
     if (elapsed >= 0.15 || (edgePushAccum >= 18 && elapsed >= 0.06)) && Date().timeIntervalSince(lastEdge) >= 0.8 {
      lastEdge=Date(); clearEdgeLocked()
      emit(["event":"edge","side":side,"fraction":edgeFraction(side, point, in: rect)])
     }
    } else { clearEdgeLocked() }
   }
   return Unmanaged.passUnretained(e)
  }
  switch type{
  case .keyDown,.keyUp:if let pair=macCodes.first(where:{$0.value==code}){var vk=pair.key;if smart{vk=[0x5b:UInt16(0xa2),0x5c:0xa3,0xa2:0x5b,0xa3:0x5c][vk] ?? vk};emit(["event":"input","packet":["kind":"key","vk":vk,"scan":0,"extended":false,"down":type == .keyDown]])}
  case .flagsChanged:
   lastFlags = e.flags
   // Combined flags cannot represent a release while the other side is held.
   if let actual = macCodes.first(where: { $0.value == code })?.key,
      [0xa0,0xa1,0xa2,0xa3,0xa4,0xa5,0x5b,0x5c].contains(actual) {
    let swap: [UInt16:UInt16] = [0x5b:0xa2,0x5c:0xa3,0xa2:0x5b,0xa3:0x5c]
    let vk = smart ? (swap[actual] ?? actual) : actual
    let down = CGEventSource.keyState(.hidSystemState, key:code)
    emit(["event":"input","packet":["kind":"key","vk":vk,"scan":0,"extended":false,"down":down]])
   }
  case .mouseMoved,.leftMouseDragged,.rightMouseDragged,.otherMouseDragged:emit(["event":"input","packet":["kind":"motion","dx":e.getIntegerValueField(.mouseEventDeltaX),"dy":e.getIntegerValueField(.mouseEventDeltaY)]])
  case .leftMouseDown,.leftMouseUp,.rightMouseDown,.rightMouseUp,.otherMouseDown,.otherMouseUp:let button=type == .leftMouseDown||type == .leftMouseUp ? 0:type == .rightMouseDown||type == .rightMouseUp ? 1:Int(e.getIntegerValueField(.mouseEventButtonNumber));emit(["event":"input","packet":["kind":"button","button":button,"down":[CGEventType.leftMouseDown,.rightMouseDown,.otherMouseDown].contains(type)]])
  case .scrollWheel:
   let continuous = e.getIntegerValueField(.scrollWheelEventIsContinuous) != 0
   scrollX += continuous ? e.getDoubleValueField(.scrollWheelEventPointDeltaAxis2) * 3 : e.getDoubleValueField(.scrollWheelEventDeltaAxis2) * 120
   scrollY += continuous ? e.getDoubleValueField(.scrollWheelEventPointDeltaAxis1) * 3 : e.getDoubleValueField(.scrollWheelEventDeltaAxis1) * 120
   let x = Int(scrollX), y = Int(scrollY)
   scrollX -= Double(x); scrollY -= Double(y)
   if x != 0 { emit(["event":"input","packet":["kind":"wheel","vertical":0,"horizontal":x]]) }
   if y != 0 { emit(["event":"input","packet":["kind":"wheel","vertical":y,"horizontal":0]]) }
  default:break};return nil
 }
 func stopAll()async{await audio.stop();lock.lock();let active=captures;captures.removeAll();let windows=sinks;sinks.removeAll();lock.unlock();for c in active.values{await c.stop()};await MainActor.run{for s in windows.values{s.stop()}}}
 func serve()throws{
  signal(SIGPIPE,SIG_IGN);guard socketPath.utf8.count<104,!FileManager.default.fileExists(atPath:socketPath) else{throw NSError(domain:"invalid existing socket",code:1)}
  let fd=socket(AF_UNIX,SOCK_STREAM,0);guard fd>=0 else{throw NSError(domain:"socket",code:Int(errno))};var addr=sockaddr_un();addr.sun_family=sa_family_t(AF_UNIX);withUnsafeMutableBytes(of:&addr.sun_path){dst in socketPath.utf8CString.withUnsafeBytes{src in memcpy(dst.baseAddress!,src.baseAddress!,src.count)}}
  let bound=withUnsafePointer(to:&addr){$0.withMemoryRebound(to:sockaddr.self,capacity:1){Darwin.bind(fd,$0,socklen_t(MemoryLayout<sockaddr_un>.size))}};guard bound==0,chmod(socketPath,0o600)==0,listen(fd,16)==0 else{close(fd);throw NSError(domain:"bind",code:Int(errno))}
  updateBounds()
  screenObserver = NotificationCenter.default.addObserver(
   forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
  ) { [weak self] _ in self?.updateBounds() }
  DispatchQueue.main.async{
   let dwellTimer = Timer(timeInterval:0.04,repeats:true){[weak self] _ in
    self?.checkEdgeDwell()
   }
   RunLoop.main.add(dwellTimer, forMode: .common)
   var pollTick:UInt64=0
   Timer.scheduledTimer(withTimeInterval:0.2,repeats:true){[weak self] _ in
    guard let self=self else{return}
    pollTick &+= 1
    if self.tap == nil && pollTick % 5 != 1 { return }
    guard CGPreflightListenEventAccess(), AXIsProcessTrusted() else {
     if let tap = self.tap {
      CGEvent.tapEnable(tap: tap, enable: false)
      CFMachPortInvalidate(tap)
      self.tap = nil
      self.release()
     }
     self.emit(["event":"alive","ready":false])
     return
    }
    if self.tap == nil { self.installTap() }
    let live = self.tap.map { CGEvent.tapIsEnabled(tap: $0) } ?? false
    self.emit(["event":"alive","ready":live && CGPreflightListenEventAccess() && AXIsProcessTrusted()])
   }
  }
  DispatchQueue.global().async{while Date()<self.deadline&&(self.owner<=0||kill(self.owner,0)==0){var event=pollfd(fd:fd,events:Int16(POLLIN),revents:0);guard poll(&event,1,100)>0 else{continue};let client=accept(fd,nil,nil);if client<0{continue};self.handle(client)};close(fd);unlink(self.socketPath);self.release();Task{await self.stopAll();exit(0)}}
 }
 func handle(_ fd:Int32){var timeout=timeval(tv_sec:2,tv_usec:0);setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&timeout,socklen_t(MemoryLayout<timeval>.size));guard let prefix=exactRead(fd,4) else{close(fd);return};let length=prefix.withUnsafeBytes{Int(UInt32(littleEndian:$0.loadUnaligned(as:UInt32.self)))};guard length>0,length<=262144,let data=exactRead(fd,length),let request=(try? JSONSerialization.jsonObject(with:data)) as? [String:Any],let method=request["method"] as? String else{close(fd);return};let p=request["params"] as? [String:Any] ?? [:]
  if method=="clipboard.png"{Task{let bytes=await MainActor.run{NSPasteboard.general.data(forType:.png) ?? Data()};_ = writePacket(fd,bytes);close(fd)};return}
  if method=="clipboard.image"{guard let prefix=exactRead(fd,4) else{close(fd);return};let n=prefix.withUnsafeBytes{Int(UInt32(littleEndian:$0.loadUnaligned(as:UInt32.self)))};guard n>0,n<=16777216,let bytes=exactRead(fd,n) else{close(fd);return};Task{let result=await MainActor.run{self.clipboard.image(bytes)};_ = writePacket(fd,jsonData(["result":result]));close(fd)};return}
  if method=="audio.subscribe"{audioFD=fd;audio.handler={ [weak self] bytes in guard let self=self,self.audioFD>=0 else{return};_ = writePacket(self.audioFD,bytes)};return}
  if method=="audio.push"{let peer=p["peer"] as? String ?? "remote";let gain=p["gain"] as? Float ?? 1;DispatchQueue.global().async{defer{close(fd)};while let head=exactRead(fd,4){let n=head.withUnsafeBytes{Int(UInt32(littleEndian:$0.loadUnaligned(as:UInt32.self)))};guard n>0,n<=23040,let bytes=exactRead(fd,n) else{break};do{try self.audio.play(peer:peer,bytes:bytes,gain:gain)}catch{self.audio.error=String(describing:error);break}}};return}
  if method=="events.subscribe"{var limit=timeval(tv_sec:0,tv_usec:250000);setsockopt(fd,SOL_SOCKET,SO_SNDTIMEO,&limit,socklen_t(MemoryLayout<timeval>.size));lock.lock();forwarding=false;if eventFD>=0{close(eventFD)};eventFD=fd;lock.unlock();return}
  if method=="video.subscribe",let id=p["id"] as? UInt64{lock.lock();videoFD[id]=fd;lock.unlock();return}
  if method=="video.push",let id=p["id"] as? UInt64 {DispatchQueue.global().async{defer{close(fd)};while let head=exactRead(fd,4){let n=head.withUnsafeBytes{Int(UInt32(littleEndian:$0.loadUnaligned(as:UInt32.self)))};guard n>0,n<=33554432,let packet=exactRead(fd,n) else{break};self.lock.lock();let sink=self.sinks[id];self.lock.unlock();guard let sink=sink else{break};do{try sink.present(packet)}catch{sink.error=String(describing:error);break}}};return}
  Task{do{let result=try await self.execute(method,p);_ = writePacket(fd,jsonData(["result":result]))}catch{_ = writePacket(fd,jsonData(["error":String(describing:error)]))};close(fd)}
 }
 func execute(_ method:String,_ p:[String:Any])async throws->Any{
  switch method{
  case "audio.configure":try await audio.configure(send:p["send_enabled"] as? Bool ?? false,receive:p["receive_enabled"] as? Bool ?? false,muteLocal:p["mute_local_on_send"] as? Bool ?? false,microphone:p["microphone"] as? Bool ?? false);return audio.status()
  case "audio.status":return audio.status()
  case "audio.stop":await audio.stop();return true
  case "audio.devices":let device=try audio.defaultOutput();return [["id":String(device),"name":"CoreAudio default output","flow":"render","default":true],["id":"mic-default","name":"系统默认麦克风","flow":"capture","default":true]]
  case "permissions":return ["screen_recording":CGPreflightScreenCaptureAccess(),"accessibility":AXIsProcessTrusted(),"input_monitoring":CGPreflightListenEventAccess(),"microphone":AVCaptureDevice.authorizationStatus(for:.audio) == .authorized]
  case "topology":return topology()
  case "edges":lock.lock();edges=p["edges"] as? [String] ?? [];clearEdgeLocked();lock.unlock();return true
  case "forward":lock.lock();defer{lock.unlock()};guard !latched||p["active"] as? Bool != true else{throw NSError(domain:"emergency latch",code:1)};generation=(p["generation"] as? NSNumber)?.uint64Value ?? 0;scrollX=0;scrollY=0;forwarding=p["active"] as? Bool ?? false;return true
  case "place":place(p["x"] as? Double ?? 0,p["y"] as? Double ?? 0);return true
  case "inject":try injectPacket(p);return true
  case "input":try injectFrame(p);return true
  case "release":release();return true
  case "emergency":emergency();return true
  case "mapping":guard let value=p["mode"] as? String,["raw","smart"].contains(value) else{throw NSError(domain:"invalid mapping",code:1)};smart=value=="smart";return value
  case "hotkey":for (key,down) in [(CGKeyCode(59),true),(58,true),(111,true),(111,false),(58,false),(59,false)]{self.key(key,down)};return true
  case "status":lock.lock();defer{lock.unlock()};return ["captured_keys":forwarding ? Int(lastFlags.rawValue.nonzeroBitCount):0,"injected_keys":pressed.count,"injected_buttons":buttons.reduce(0){$0 | 1<<$1},"injected_events":injected,"uipi_blocked":!AXIsProcessTrusted(),"emergency_latched":latched,"edges":edges]
  case "clipboard.promise":return try await MainActor.run{try clipboard.promises(p)}
  case "clipboard.read":return await MainActor.run{()->[String:Any] in let pb=NSPasteboard.general;return ["has_png":pb.availableType(from:[.png]) != nil,"change":pb.changeCount,"text":pb.string(forType:.string) ?? "","files":(pb.readObjects(forClasses:[NSURL.self],options:[.urlReadingFileURLsOnly:true]) as? [URL] ?? []).map{$0.path}]}
  case "clipboard.text":return await MainActor.run{let pb=NSPasteboard.general;pb.clearContents();return pb.setString(p["text"] as? String ?? "",forType:.string)}
  case "video.capture":
   guard let id=p["id"] as? UInt64,let display=p["display_id"] as? UInt32 else{throw NSError(domain:"capture id missing",code:1)}
   let c=try Capture(path:"-",codec:p["codec"] as? String == "hevc" ? kCMVideoCodecType_HEVC:kCMVideoCodecType_H264)
   c.unitHandler={ [weak self] unit,pts in guard let self=self else{return};self.lock.lock();let fd=self.videoFD[id] ?? -1;self.lock.unlock();if fd>=0{var payload=Data([c.codec==kCMVideoCodecType_HEVC ? 5:4]);var timestamp=pts.littleEndian;payload.append(withUnsafeBytes(of:&timestamp){Data($0)});payload.append(unit);_ = writePacket(fd,payload)}}
   c.keepAwake=p["presentation"] as? String == "takeover";try await c.start(displayID:display);lock.lock();captures[id]=c;lock.unlock();return ["hardware_encoding":c.hardware]
  case "video.render":guard let id=p["id"] as? UInt64 else{throw NSError(domain:"render id missing",code:1)};let sink=await MainActor.run{VideoSink(takeover:p["presentation"] as? String=="takeover")};lock.lock();sinks[id]=sink;lock.unlock();return true
  case "video.present":throw NSError(domain:"media bytes require dedicated binary stream",code:1)
  case "video.status":let id=p["id"] as? UInt64 ?? 0;lock.lock();defer{lock.unlock()};if let c=captures[id]{return ["running":true,"frames":c.encoded,"hardware_encoding":c.hardware,"codec":c.codec==kCMVideoCodecType_HEVC ? "hevc":"h264","encoded_bytes":c.bytes,"last_error":c.lastError ?? "","idle_sleep_assertion":c.assertion,"system_sleep_assertion":c.systemAssertion,"power_error":c.powerError]};if let sink=sinks[id]{return ["running":!sink.closed&&sink.error==nil,"frames":sink.frames,"hardware_decoding":sink.hardware,"last_error":sink.error ?? ""]};return ["running":false]
  case "video.stop":let id=p["id"] as? UInt64 ?? 0;lock.lock();let capture=captures.removeValue(forKey:id);let sink=sinks.removeValue(forKey:id);if let fd=videoFD.removeValue(forKey:id){close(fd)};lock.unlock();if let c=capture{await c.stop()};if let s=sink{await MainActor.run{s.stop()}};return true
  default:throw NSError(domain:"unknown native method \(method)",code:1)
  }
 }
}
