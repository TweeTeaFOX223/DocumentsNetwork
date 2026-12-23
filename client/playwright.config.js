import { defineConfig } from "@playwright/test";

const port = 3970;
// CIの計算は手元より遅いため、結果が出るまで長く待つ
const isCi = Boolean(process.env.CI);

export default defineConfig({
    testDir: "tests",
    fullyParallel: true,
    forbidOnly: isCi,
    workers: 4,
    timeout: isCi ? 240_000 : 90_000,
    expect: { timeout: isCi ? 60_000 : 15_000 },
    reporter: isCi ? [["list"], ["github"], ["html", { open: "never" }]] : "list",
    use: {
        baseURL: `http://localhost:${port}`,
        viewport: { width: 1440, height: 900 },
        locale: "ja-JP",
        trace: "retain-on-failure"
    },
    projects: [{ name: "chromium", use: { browserName: "chromium" } }],
    // 画面は実行ファイルに埋め込まれるため、テストのたびにビルドし直す(変更がなければすぐに終わる)
    webServer: {
        command: `cargo run --release --locked -- --data ../0_data --port ${port} --no-open --seed 1 --store ../client/test-results/store`,
        cwd: "../app",
        url: `http://localhost:${port}/api/v1/health`,
        timeout: 15 * 60_000,
        reuseExistingServer: false
    }
});
