// 基准测试用的临时观察脚本：只打印窗口事件的时间戳，不做任何操作
function log(tag, w) {
    print("TMBENCH " + tag + " class=" + w.resourceClass + " title=" + w.caption + " t=" + Date.now());
}
workspace.windowAdded.connect(function (w) { log("added", w); });
workspace.windowActivated.connect(function (w) { if (w) { log("activated", w); } });
