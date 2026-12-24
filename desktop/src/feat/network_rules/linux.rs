#[cfg(target_os = "linux")]
pub(super) async fn connected() -> anyhow::Result<Vec<String>> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::process::Command::new("nmcli")
            .args(["-t", "-f", "NAME,TYPE,DEVICE", "connection", "show", "--active"])
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    anyhow::ensure!(output.status.success(), "nmcli failed: {}", output.status);
    Ok(parse(std::str::from_utf8(&output.stdout)?))
}

fn parse(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = [String::new(), String::new(), String::new()];
            let mut index = 0;
            let mut chars = line.chars();
            while let Some(ch) = chars.next() {
                match ch {
                    '\\' => fields[index].push(chars.next()?),
                    ':' if index < 2 => index += 1,
                    ':' => return None,
                    _ => fields[index].push(ch),
                }
            }
            let [name, kind, device] = fields;
            if device.is_empty()
                || device == "--"
                || kind.is_empty()
                || matches!(
                    kind.as_str(),
                    "tun" | "tap" | "bridge" | "loopback" | "docker" | "vpn" | "wireguard" | "ip-tunnel"
                )
                || device.starts_with("docker")
            {
                return None;
            }
            Some(name)
        })
        .collect()
}

#[test]
fn nmcli_names_and_virtual_interfaces() {
    let output = r"Lab\:2\\A:802-11-wireless:wlp1
Wired:ethernet:eth0
T:tun:tun0
B:bridge:br0
L:loopback:lo
D:docker:docker0
V:vpn:tun1
W:wireguard:wg0
Broken:wifi:
Missing";
    assert_eq!(parse(output), [r"Lab:2\A", "Wired"]);
}
