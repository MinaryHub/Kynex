package kr.smic.kynex;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.Environment;
import android.print.PrintAttributes;
import android.print.PrintManager;
import android.util.Base64;
import android.view.Gravity;
import android.view.View;
import android.webkit.CookieManager;
import android.webkit.JavascriptInterface;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.URI;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.Iterator;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;

/**
 * KYNEX on Android: the program itself — the one the desktop runs, built
 * for this device and carried as a native library (libkynex.so) — started
 * here, and its viewer shown in a WebView from 127.0.0.1. The projects are
 * kept in the app's own folder (Android/data/kr.smic.kynex/files/projects,
 * which a file manager or a computer can reach), KYNEX's settings in the
 * app's private one.
 */
public class MainActivity extends Activity {
    private static final int PICK_FILE = 1;
    private static final int MAX_AI_RESPONSE = 16 << 20;

    private Process kynex;
    private ServerSocket httpHelper;
    private ExecutorService helperPool;
    private boolean destroyed = false;
    private long lastBackPress = 0L;
    private WebView view;
    private TextView note;
    private ValueCallback<Uri[]> picking;

    private static String randomHex(int bytes) {
        byte[] raw = new byte[bytes];
        new SecureRandom().nextBytes(raw);
        StringBuilder sb = new StringBuilder(bytes * 2);
        for (byte b : raw) {
            sb.append(String.format("%02x", b & 0xff));
        }
        return sb.toString();
    }

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(0xff0e1013);
        view = new WebView(this);
        view.setBackgroundColor(0xff0e1013);
        view.setVisibility(View.INVISIBLE);
        note = new TextView(this);
        note.setTextColor(0xffaab2c0);
        note.setTextSize(15);
        note.setGravity(Gravity.CENTER);
        note.setText("KYNEX…");
        root.addView(view, new FrameLayout.LayoutParams(-1, -1));
        root.addView(note, new FrameLayout.LayoutParams(-1, -1));
        // Clear of the status and navigation bars, and of the keyboard.
        root.setFitsSystemWindows(true);
        setContentView(root);

        CookieManager.getInstance().setAcceptCookie(true);
        WebSettings s = view.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        s.setSupportZoom(false);
        view.addJavascriptInterface(new Bridge(), "KynexAndroid");
        view.setDownloadListener((url, userAgent, contentDisposition, mimetype, contentLength) -> {
            if (url != null && (url.startsWith("https://") || url.startsWith("http://"))) {
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
                } catch (Exception ignored) {
                }
            }
        });
        view.setWebViewClient(new WebViewClient() {
            // The viewer stays here; a link elsewhere — an API key's page,
            // the manual, an APK update — opens in the browser.
            @Override
            public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                Uri u = r.getUrl();
                if ("127.0.0.1".equals(u.getHost())) return false;
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, u));
                } catch (Exception e) {
                    // No browser to open it: left alone.
                }
                return true;
            }
        });
        view.setWebChromeClient(new WebChromeClient() {
            // A model or a plan chosen to bring in.
            @Override
            public boolean onShowFileChooser(WebView v, ValueCallback<Uri[]> done, FileChooserParams p) {
                if (picking != null) picking.onReceiveValue(null);
                picking = done;
                Intent pick = new Intent(Intent.ACTION_GET_CONTENT);
                pick.addCategory(Intent.CATEGORY_OPENABLE);
                pick.setType("*/*");
                try {
                    startActivityForResult(pick, PICK_FILE);
                } catch (Exception e) {
                    picking = null;
                    return false;
                }
                return true;
            }
        });
        new Thread(this::start, "kynex").start();
    }

    /** JS bridge for blob exports (CSV, controller scripts, WebM) and printable HTML reports on Android. */
    public final class Bridge {
        @JavascriptInterface
        public boolean saveExport(String fileName, String mime, String base64Data) {
            try {
                String cleanName = (fileName == null || fileName.trim().isEmpty())
                        ? "kynex-export.bin"
                        : new File(fileName).getName().replaceAll("[\\\\/:*?\"<>|]", "_");
                byte[] bytes = Base64.decode(base64Data, Base64.DEFAULT);
                File baseDir = getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS);
                if (baseDir == null) baseDir = new File(getFilesDir(), "exports");
                if (!baseDir.exists()) baseDir.mkdirs();
                File out = new File(baseDir, cleanName);
                try (FileOutputStream fos = new FileOutputStream(out)) {
                    fos.write(bytes);
                }
                File finalOut = out;
                runOnUiThread(() -> Toast.makeText(
                        MainActivity.this,
                        finalOut.getAbsolutePath(),
                        Toast.LENGTH_LONG
                ).show());
                return true;
            } catch (Exception e) {
                return false;
            }
        }

        @JavascriptInterface
        public boolean printHtml(String title, String html) {
            if (html == null || html.isEmpty()) return false;
            runOnUiThread(() -> {
                try {
                    WebView printView = new WebView(MainActivity.this);
                    printView.setWebViewClient(new WebViewClient() {
                        @Override
                        public void onPageFinished(WebView v, String url) {
                            PrintManager pm = (PrintManager) getSystemService(Context.PRINT_SERVICE);
                            if (pm != null) {
                                String jobName = (title == null || title.isEmpty()) ? "KYNEX Report" : title;
                                pm.print(jobName, v.createPrintDocumentAdapter(jobName), new PrintAttributes.Builder().build());
                            }
                        }
                    });
                    printView.loadDataWithBaseURL("http://127.0.0.1/", html, "text/html", "UTF-8", null);
                } catch (Exception ignored) {
                }
            });
            return true;
        }
    }

    /** KYNEX started on a port of its own, and its viewer opened once it answers. */
    private void start() {
        try {
            String localToken = randomHex(16);
            String helperToken = randomHex(16);
            int helperPort = startHttpHelper(helperToken);
            File home = getFilesDir();
            File outside = getExternalFilesDir(null);
            File projects = new File(outside != null ? outside : home, "projects");
            projects.mkdirs();
            File program = new File(getApplicationInfo().nativeLibraryDir, "libkynex.so");

            Process proc = null;
            int chosenPort = 0;
            Exception lastErr = null;
            for (int attempt = 0; attempt < 3; attempt++) {
                synchronized (this) {
                    if (destroyed) return;
                }
                int port;
                try (ServerSocket free = new ServerSocket(0)) {
                    port = free.getLocalPort();
                }
                ProcessBuilder b = new ProcessBuilder(program.getPath(), "view", "--port", String.valueOf(port));
                Map<String, String> env = b.environment();
                env.put("HOME", home.getPath());
                env.put("KYNEX_PROJECTS", projects.getPath());
                env.put("TMPDIR", getCacheDir().getPath());
                env.put("KYNEX_LOCAL_TOKEN", localToken);
                if (helperPort > 0) {
                    env.put("KYNEX_HTTP_HELPER", "127.0.0.1:" + helperPort + ":" + helperToken);
                }
                b.directory(home);
                b.redirectErrorStream(true);
                b.redirectOutput(new File(getCacheDir(), "kynex.log"));
                Process p = b.start();
                synchronized (this) {
                    if (destroyed) {
                        p.destroyForcibly();
                        return;
                    }
                    kynex = p;
                }
                String probeUrl = "http://127.0.0.1:" + port + "/api/v1/health?key=" + localToken;
                boolean up = false;
                for (int tries = 0; tries < 150; tries++) {
                    if (!p.isAlive()) {
                        lastErr = new Exception("KYNEX ended (" + p.exitValue() + ")");
                        break;
                    }
                    if (answers(probeUrl)) {
                        up = true;
                        break;
                    }
                    Thread.sleep(200);
                }
                if (up) {
                    proc = p;
                    chosenPort = port;
                    break;
                }
                if (p.isAlive()) {
                    p.destroyForcibly();
                }
            }
            if (proc == null) {
                throw lastErr != null ? lastErr : new Exception("KYNEX does not answer");
            }
            String baseOrigin = "http://127.0.0.1:" + chosenPort;
            String authUrl = baseOrigin + "/?key=" + localToken;
            runOnUiThread(() -> {
                synchronized (MainActivity.this) {
                    if (destroyed || view == null) return;
                }
                CookieManager.getInstance().setCookie(
                        baseOrigin,
                        "kynex_key=" + localToken + "; Path=/; SameSite=Strict"
                );
                view.loadUrl(authUrl);
                view.setVisibility(View.VISIBLE);
                note.setVisibility(View.GONE);
            });
        } catch (Exception e) {
            runOnUiThread(() -> {
                synchronized (MainActivity.this) {
                    if (destroyed || note == null) return;
                }
                note.setText("KYNEX could not start:\n" + e.getMessage());
            });
        }
    }

    /**
     * Loopback HTTPS helper for KYNEX's release checker and AI proxy on Android
     * (where `/system/bin/curl` is absent), guarded by a per-launch shared token
     * and bounded thread pool.
     */
    private int startHttpHelper(String helperToken) {
        try {
            ServerSocket srv = new ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"));
            ExecutorService pool = Executors.newFixedThreadPool(4, r -> {
                Thread t = new Thread(r, "kynex-http-req");
                t.setDaemon(true);
                return t;
            });
            synchronized (this) {
                if (destroyed) {
                    srv.close();
                    pool.shutdownNow();
                    return 0;
                }
                httpHelper = srv;
                helperPool = pool;
            }
            Thread t = new Thread(() -> {
                while (!srv.isClosed()) {
                    try {
                        Socket client = srv.accept();
                        try {
                            pool.execute(() -> serveHelperClient(client, helperToken));
                        } catch (Exception rejected) {
                            try { client.close(); } catch (Exception ignored) {}
                        }
                    } catch (Exception e) {
                        break;
                    }
                }
            }, "kynex-http");
            t.setDaemon(true);
            t.start();
            return srv.getLocalPort();
        } catch (Exception e) {
            return 0;
        }
    }

    private static boolean allowedUpdateUrl(String u) {
        if (u == null) return false;
        try {
            URI uri = new URI(u).normalize();
            if (!"https".equalsIgnoreCase(uri.getScheme())) return false;
            String host = uri.getHost();
            String path = uri.getPath();
            if (host == null || path == null || path.contains("..")) return false;
            host = host.toLowerCase();
            if ("api.github.com".equals(host)) {
                return path.startsWith("/repos/MinaryHub/Kynex/");
            }
            if ("github.com".equals(host)) {
                return path.startsWith("/MinaryHub/Kynex/");
            }
            return "objects.githubusercontent.com".equals(host)
                    || "release-assets.githubusercontent.com".equals(host);
        } catch (Exception e) {
            return false;
        }
    }

    private static String readLineAscii(InputStream in, int maxLen) throws IOException {
        ByteArrayOutputStream buf = new ByteArrayOutputStream();
        while (buf.size() < maxLen) {
            int b = in.read();
            if (b < 0) return buf.size() == 0 ? null : buf.toString("UTF-8");
            if (b == '\n') break;
            if (b != '\r') buf.write(b);
        }
        return buf.toString("UTF-8");
    }

    private static byte[] readExact(InputStream in, int len) throws IOException {
        byte[] out = new byte[len];
        int off = 0;
        while (off < len) {
            int n = in.read(out, off, len - off);
            if (n < 0) throw new IOException("short payload");
            off += n;
        }
        return out;
    }

    private static void serveHelperClient(Socket client, String expectedToken) {
        try (Socket s = client) {
            s.setSoTimeout(185_000);
            InputStream rawIn = s.getInputStream();
            OutputStream out = s.getOutputStream();
            String line = readLineAscii(rawIn, 8192);
            if (line == null) return;
            String prefix = "AUTH " + expectedToken + " ";
            if (!line.startsWith(prefix)) {
                out.write("ERR unauthorized\n".getBytes(StandardCharsets.UTF_8));
                out.flush();
                return;
            }
            String cmd = line.substring(prefix.length()).trim();
            if (cmd.startsWith("POST_AI ")) {
                int payloadLen = Integer.parseInt(cmd.substring("POST_AI ".length()).trim());
                if (payloadLen <= 0 || payloadLen > (4 << 20)) {
                    out.write("ERR bad payload size\n".getBytes(StandardCharsets.UTF_8));
                    out.flush();
                    return;
                }
                byte[] jsonBytes = readExact(rawIn, payloadLen);
                serveAiPost(jsonBytes, out);
                return;
            }
            if (cmd.startsWith("GET ")) {
                cmd = cmd.substring(4).trim();
            }
            int sp = cmd.indexOf(' ');
            int sec = 30;
            String target = cmd;
            if (sp > 0) {
                try { sec = Math.max(5, Math.min(1800, Integer.parseInt(cmd.substring(0, sp).trim()))); }
                catch (NumberFormatException ignored) {}
                target = cmd.substring(sp + 1).trim();
            }
            if (!allowedUpdateUrl(target)) {
                out.write("ERR forbidden URL\n".getBytes(StandardCharsets.UTF_8));
                out.flush();
                return;
            }
            HttpURLConnection c = null;
            try {
                String current = target;
                for (int hops = 0; hops < 5; hops++) {
                    URL baseUrl = new URL(current);
                    c = (HttpURLConnection) baseUrl.openConnection();
                    c.setInstanceFollowRedirects(false);
                    c.setConnectTimeout(20_000);
                    c.setReadTimeout(sec * 1000);
                    c.setRequestProperty("User-Agent", "KYNEX");
                    c.setRequestProperty("Accept", "application/vnd.github+json, application/octet-stream");
                    int code = c.getResponseCode();
                    if (code >= 300 && code < 400) {
                        String loc = c.getHeaderField("Location");
                        c.disconnect();
                        if (loc == null) {
                            out.write("ERR redirect blocked\n".getBytes(StandardCharsets.UTF_8));
                            out.flush();
                            return;
                        }
                        String resolved = new URL(baseUrl, loc).toString();
                        if (!allowedUpdateUrl(resolved)) {
                            out.write("ERR redirect blocked\n".getBytes(StandardCharsets.UTF_8));
                            out.flush();
                            return;
                        }
                        current = resolved;
                        continue;
                    }
                    if (code != 200) {
                        out.write(("ERR HTTP " + code + "\n").getBytes(StandardCharsets.UTF_8));
                        out.flush();
                        return;
                    }
                    out.write("OK\n".getBytes(StandardCharsets.UTF_8));
                    try (InputStream body = c.getInputStream()) {
                        byte[] buf = new byte[16384];
                        int n;
                        while ((n = body.read(buf)) >= 0) {
                            out.write(buf, 0, n);
                        }
                    }
                    out.flush();
                    return;
                }
                out.write("ERR too many redirects\n".getBytes(StandardCharsets.UTF_8));
                out.flush();
            } finally {
                if (c != null) c.disconnect();
            }
        } catch (Exception ignored) {
        }
    }

    private static void serveAiPost(byte[] jsonBytes, OutputStream out) throws IOException {
        HttpURLConnection c = null;
        try {
            JSONObject req = new JSONObject(new String(jsonBytes, StandardCharsets.UTF_8));
            String urlStr = req.optString("url", "").trim();
            if (!(urlStr.startsWith("https://") || urlStr.startsWith("http://"))) {
                out.write("ERR invalid URL\n".getBytes(StandardCharsets.UTF_8));
                out.flush();
                return;
            }
            c = (HttpURLConnection) new URL(urlStr).openConnection();
            c.setInstanceFollowRedirects(true);
            c.setRequestMethod("POST");
            c.setDoOutput(true);
            c.setConnectTimeout(20_000);
            c.setReadTimeout(180_000);
            JSONObject headers = req.optJSONObject("headers");
            if (headers != null) {
                Iterator<String> keys = headers.keys();
                while (keys.hasNext()) {
                    String k = keys.next();
                    c.setRequestProperty(k, headers.optString(k, ""));
                }
            }
            byte[] bodyBytes = req.optString("body", "").getBytes(StandardCharsets.UTF_8);
            c.setFixedLengthStreamingMode(bodyBytes.length);
            try (OutputStream reqOut = c.getOutputStream()) {
                reqOut.write(bodyBytes);
            }
            int code = c.getResponseCode();
            String retryAfter = c.getHeaderField("Retry-After");
            String statusLine = (retryAfter != null && !retryAfter.trim().isEmpty())
                    ? ("HTTP " + code + " " + retryAfter.trim() + "\n")
                    : ("HTTP " + code + "\n");
            out.write(statusLine.getBytes(StandardCharsets.UTF_8));
            InputStream respIn = code >= 400 ? c.getErrorStream() : c.getInputStream();
            if (respIn != null) {
                try (InputStream body = respIn) {
                    byte[] buf = new byte[16384];
                    int total = 0;
                    int n;
                    while ((n = body.read(buf)) >= 0) {
                        total += n;
                        if (total > MAX_AI_RESPONSE) break;
                        out.write(buf, 0, n);
                    }
                }
            }
            out.flush();
        } catch (Exception e) {
            String msg = e.getMessage() != null ? e.getMessage().replace('\n', ' ').replace('\r', ' ') : "request failed";
            out.write(("ERR " + msg + "\n").getBytes(StandardCharsets.UTF_8));
            out.flush();
        } finally {
            if (c != null) c.disconnect();
        }
    }

    private static boolean answers(String url) {
        try {
            HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
            c.setConnectTimeout(300);
            c.setReadTimeout(1000);
            int code = c.getResponseCode();
            c.disconnect();
            return code == 200;
        } catch (Exception e) {
            return false;
        }
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        if (view != null && view.canGoBack()) {
            view.goBack();
            return;
        }
        long now = System.currentTimeMillis();
        if (now - lastBackPress < 2000L) {
            super.onBackPressed();
            return;
        }
        lastBackPress = now;
        if (view != null) {
            view.evaluateJavascript(
                    "window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));",
                    null
            );
        }
        Toast.makeText(this, "한 번 더 뒤로 가기를 누르면 종료됩니다", Toast.LENGTH_SHORT).show();
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (request != PICK_FILE || picking == null) return;
        Uri[] files = result == RESULT_OK && data != null && data.getData() != null ? new Uri[] {data.getData()} : null;
        picking.onReceiveValue(files);
        picking = null;
    }

    @Override
    protected void onDestroy() {
        // KYNEX ends with its window: wait briefly so its file lock is released
        // before any recreated Activity starts a fresh instance.
        Process proc;
        ServerSocket srv;
        ExecutorService pool;
        synchronized (this) {
            destroyed = true;
            proc = kynex;
            kynex = null;
            srv = httpHelper;
            httpHelper = null;
            pool = helperPool;
            helperPool = null;
        }
        if (srv != null) {
            try { srv.close(); } catch (Exception ignored) {}
        }
        if (pool != null) {
            pool.shutdownNow();
        }
        if (proc != null) {
            proc.destroy();
            try {
                if (!proc.waitFor(2, TimeUnit.SECONDS)) {
                    proc.destroyForcibly();
                    proc.waitFor(500, TimeUnit.MILLISECONDS);
                }
            } catch (InterruptedException ignored) {
                proc.destroyForcibly();
            }
        }
        if (view != null) {
            view.destroy();
            view = null;
        }
        super.onDestroy();
    }
}
