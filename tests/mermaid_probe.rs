// 快速探针：渲染 flowchart 并统计非透明像素
use typemark::mermaid;
#[test]
fn probe() {
    let img = mermaid::render_to_bitmap("flowchart LR\n    A[源文本] --> B[解析]\n    B --> C[渲染]\n", 800.0, 416.0)
        .expect("渲染失败");
    let size = img.size(0);
    let bytes = img.as_bytes(0).unwrap();
    let mut opaque = 0usize;
    for i in (3..bytes.len()).step_by(4) {
        if bytes[i] > 10 {
            opaque += 1;
        }
    }
    println!("尺寸 {:?}，总像素 {}，不透明像素 {}，比率 {:.3}",
        size, bytes.len() / 4, opaque, opaque as f64 / (bytes.len() / 4) as f64);
    assert!(opaque > 100, "位图是空的！");
}
