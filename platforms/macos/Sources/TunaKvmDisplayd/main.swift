import Foundation
import Darwin
import DisplayAPI
// Length-prefixed JSON on a user-only Unix socket. Exit always destroys owned displays.
let args = CommandLine.arguments
func option(_ name: String) -> String? { guard let i=args.firstIndex(of:name),i+1<args.count else{return nil};return args[i+1] }
guard let path=option("--socket"), let seconds=Double(option("--auto-exit-secs") ?? "60"), seconds>0,seconds<=3600,path.utf8.count<104 else {fatalError("--socket <path> --auto-exit-secs <1..3600>")}
guard !FileManager.default.fileExists(atPath:path) else {fatalError("socket path already exists")}
let server=socket(AF_UNIX,SOCK_STREAM,0)
guard server>=0 else {fatalError("socket: \(errno)")}
var address=sockaddr_un();address.sun_family=sa_family_t(AF_UNIX)
withUnsafeMutableBytes(of:&address.sun_path){ dst in _=path.utf8CString.withUnsafeBytes{src in memcpy(dst.baseAddress!,src.baseAddress!,src.count)} }
let bound=withUnsafePointer(to:&address){p in p.withMemoryRebound(to:sockaddr.self,capacity:1){bind(server,$0,socklen_t(MemoryLayout<sockaddr_un>.size))}}
guard bound==0,chmod(path,0o600)==0,listen(server,4)==0 else {fatalError("bind/listen: \(errno)")}
var owned:[UInt32:UnsafeMutableRawPointer]=[:]
// Only a direct child may follow an owner. Standalone probes stay time bounded.
let owner = option("--owner-pid").flatMap(Int32.init)
if let owner = owner, owner <= 1 || owner != getppid() { exit(2) }
let deadline = owner == nil ? Date().addingTimeInterval(seconds) : Date.distantFuture
func exact(_ fd:Int32,_ size:Int)->Data? {
    var data=Data(count:size);var n=0
    while n<size { let got=data.withUnsafeMutableBytes{read(fd,$0.baseAddress!.advanced(by:n),size-n)}; if got<=0{return nil}; n+=got }
    return data
}
func respond(_ fd:Int32,_ v:[String:Any]) {
    guard let bytes=try? JSONSerialization.data(withJSONObject:v) else{return}
    var count=UInt32(bytes.count).littleEndian
    let data=withUnsafeBytes(of:&count){Data($0)}+bytes
    data.withUnsafeBytes{p in var n=0; while n<p.count {let sent=write(fd,p.baseAddress!.advanced(by:n),p.count-n);if sent<=0{break};n+=sent}}
}
signal(SIGPIPE,SIG_IGN)
while Date() < deadline && (owner == nil || owner == getppid()) {
    var event=pollfd(fd:server,events:Int16(POLLIN),revents:0)
    guard poll(&event,1,100)>0 else {continue}
    let fd=accept(server,nil,nil);if fd<0{continue}
    var timeout=timeval(tv_sec:1,tv_usec:0);setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&timeout,socklen_t(MemoryLayout<timeval>.size))
    defer{close(fd)}
    do {
        guard let prefix=exact(fd,4) else{continue}
        let size=prefix.withUnsafeBytes{Int(UInt32(littleEndian:$0.loadUnaligned(as:UInt32.self)))}
        guard size>0,size<=65536,let data=exact(fd,size),let req=try JSONSerialization.jsonObject(with:data) as? [String:Any],let method=req["method"] as? String else {throw NSError(domain:"invalid request",code:1)}
        let p=req["params"] as? [String:Any] ?? [:]
        switch method {
        case "display.create":
            guard owned.count<16,let width=p["width"] as? UInt32,let height=p["height"] as? UInt32 else {throw NSError(domain:"invalid dimensions or resource limit",code:2)}
            let serial=UInt32.random(in:1...UInt32.max)
            guard let handle=TKDisplayCreate("TunaKVM \(serial)",width,height,p["refresh_hz"] as? Double ?? 60,p["hidpi"] as? Bool ?? false,serial) else {throw NSError(domain:"CGVirtualDisplay creation failed",code:3)}
            let id=TKDisplayID(handle);owned[id]=handle
            respond(fd,["jsonrpc":"2.0","id":req["id"] ?? NSNull(),"result":["display_id":id]])
        case "display.destroy":
            guard let id=p["display_id"] as? UInt32,let handle=owned.removeValue(forKey:id) else {throw NSError(domain:"display not owned",code:4)}
            TKDisplayDestroy(handle);respond(fd,["jsonrpc":"2.0","id":req["id"] ?? NSNull(),"result":["destroyed":id,"restart_when_idle":owned.isEmpty]])
        case "display.enumerate":respond(fd,["jsonrpc":"2.0","id":req["id"] ?? NSNull(),"result":Array(owned.keys)])
        default: throw NSError(domain:"unsupported method",code:5)
        }
    } catch {respond(fd,["jsonrpc":"2.0","id":NSNull(),"error":["code":-32000,"message":String(describing:error)]])}
}
for handle in owned.values {TKDisplayDestroy(handle)}
close(server);unlink(path)
