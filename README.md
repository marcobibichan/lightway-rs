# lightway-rs

以 Rust 與 `worker-rs` 實作的 Cloudflare Worker，提供 VLESS over XHTTP `stream-one`，並由 Cloudflare edge 處理 TLS 與 ECH。

## 技術棧

- **語言與執行環境**：Rust 2021、WebAssembly（`wasm32-unknown-unknown`）、Cloudflare Workers。
- **Worker 框架**：`worker`／`worker-sys` 0.9.0（workers-rs）、`wasm-bindgen`、`web-sys`。
- **網路與串流**：Cloudflare Workers TCP sockets、原生 Web Streams、`IdentityTransformStream` 與 `pipeTo`。
- **協議**：VLESS、XHTTP `stream-one`、HTTP/2、TLS、ECH、XMUX。
- **設定與序列化**：TOML、Serde、Serde JSON、`url`、`uuid`。
- **部署工具**：`worker-build`、Wrangler。

## 特性

- 每條代理連線使用一次 XHTTP `stream-one` request。
- 使用原生 Web Streams `pipeTo` 轉發首包之後的資料，避免逐 chunk 進出 JS/WASM。
- 支援 VLESS TCP 與 IPv4、IPv6、domain 目標。
- 秘密路徑的 GET 回傳 `vless://` 分享連結，POST 處理代理流量。
- 其他路徑一律以 302 跳轉到設定的 GitHub 頁面。
- 域名、UUID、秘密路徑與部署路由均不納入版本控制。
- 分享連結包含 ECH DNS 查詢與可設定的 XMUX。

## 相容範圍

目前固定使用：

- Xray-core 26.11.9 與 v2rayN 相容設定。
- VLESS `encryption=none`，不設定 `flow`。
- XHTTP `mode=stream-one`，TLS ALPN `h2`。
- TCP only；不支援 UDP、Mux/XUDP、Reverse、Vision 或 REALITY。

## 平台限制

- Cloudflare Workers 的 outbound TCP `connect()` 不能連到 Cloudflare IP ranges，因此直接代理 Cloudflare 託管的目標網站會失敗。localhost、private IP 與 port 25 也受限制。
- Free/Pro zone 的單一 request body 上限為 100MB；單條 `stream-one` 連線的累計上傳仍受此限制。
- Workers Free 的 10ms 是實際 CPU 時間，不是連線的 wall-clock 時長。
- Cloudflare 託管 ECH 的 outer SNI 固定為 `cloudflare-ech.com`，不能由 Worker 改成其他域名。
- 原生 `pipeTo` 可減少 JS/WASM 橋接成本，但尚未完成與純 JavaScript 實作的 CPU 對照，不能據此宣稱一定較省 CPU。

## 建置需求

- Rust 1.91 或更新版本
- `wasm32-unknown-unknown` target
- `worker-build` 0.9.0
- Wrangler 4
- 已加入 Cloudflare zone 的域名
- 新版 v2rayN／Xray-core 客戶端

安裝建置工具：

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked worker-build --version 0.9.0
```

## 設定

建立兩份私密設定：

```sh
cp config.example.toml config.toml
cp wrangler.private.example.toml wrangler.private.toml
```

### `config.toml`

設定 Worker 執行與分享連結所需資料：

- `domain`：Worker 的正式 Custom Domain，不含 scheme、port 或 path。
- `uuid`：VLESS 使用者 UUID。
- `secret_path`：顯示分享連結與接收代理流量的秘密路徑。
- `github_url`：所有非設定路徑的 302 目標。
- `name`：分享連結的節點名稱。
- `ech`：Xray 用來取得 ECHConfig 的 DNS 查詢字串，預設為 `https://1.1.1.1/dns-query`。
- `[xmux]`：寫入分享連結 `extra` 的 XMUX 設定。

`config.toml` 在編譯時嵌入 Worker，修改後必須重新部署。完整 `vless://` 連結等同代理憑證，不應公開或寫入日誌。

### `wrangler.private.toml`

設定 Worker build 與 Custom Domain route：

```toml
routes = [
    { pattern = "your-domain.example.com", custom_domain = true },
]
```

這份檔案與 `config.toml` 都已列入 `.gitignore`。使用 Custom Domain route 時，Wrangler 預設會停用 `workers.dev`；如仍需同時啟用，請在私密 Wrangler 設定加入：

```toml
workers_dev = true
```

## 測試與部署

```sh
cargo test
cargo clippy --target wasm32-unknown-unknown -- -D warnings
wrangler deploy --config wrangler.private.toml --dry-run
wrangler deploy --config wrangler.private.toml
```

本專案不使用 `wrangler dev` 作為驗證方式。正式協議與 ECH 相容性應在實際 Custom Domain 上測試。

## 使用

部署後，以瀏覽器開啟：

```text
https://<your-domain><secret_path>
```

頁面會以 `text/plain` 顯示完整 `vless://` 連結，可匯入支援 XHTTP `stream-one` 與 ECH 的新版 v2rayN／Xray-core。其他路徑會跳轉到設定的 GitHub 頁面。

Cloudflare zone 必須提供包含 `ech` 參數的 DNS HTTPS record。Free zones 預設啟用 ECH；其他方案可在 Edge Certificates 設定中啟用。客戶端也必須支援並實際使用 ECH，僅修改 SNI 並不等同 ECH。

## 授權

本專案採用 [PolyForm Noncommercial License 1.0.0](https://polyformproject.org/licenses/noncommercial/1.0.0)。允許非商業使用、修改與散布；商業使用需要另行取得授權。這是 source-available 授權，不是 OSI 定義下的開源授權。完整條款見 [LICENSE](LICENSE)。
