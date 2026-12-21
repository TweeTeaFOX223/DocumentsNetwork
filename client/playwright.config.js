import { defineConfig } from "@playwright/test";

const port = 3970;

export default defineConfig({
    testDir: "tests",
    fullyParallel: true,
    forbidOnly: Boolean(process.env.CI),
    workers: 4,
    timeout: 90_000,
    expect: { timeout: 15_000 },
    reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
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
