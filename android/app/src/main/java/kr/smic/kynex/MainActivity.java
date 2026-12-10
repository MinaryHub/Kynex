package kr.smic.kynex;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.TextView;

import java.io.BufferedReader;
import java.io.File;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.Map;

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

    private Process kynex;
    private ServerSocket httpHelper;
    private WebView view;
    private TextView note;
    private ValueCallback<Uri[]> picking;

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

        WebSettings s = view.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        s.setSupportZoom(false);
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

    /** KYNEX started on a port of its own, and its viewer opened once it answers. */
    private void start() {
        try {
            int port;
            try (ServerSocket free = new ServerSocket(0)) {
                port = free.getLocalPort();
            }
            int helperPort = startHttpHelper();
            File home = getFilesDir();
            File outside = getExternalFilesDir(null);
            File projects = new File(outside != null ? outside : home, "projects");
            projects.mkdirs();
            File program = new File(getApplicationInfo().nativeLibraryDir, "libkynex.so");
            ProcessBuilder b = new ProcessBuilder(program.getPath(), "view", "--port", String.valueOf(port));
            Map<String, String> env = b.environment();
            env.put("HOME", home.getPath());
            env.put("KYNEX_PROJECTS", projects.getPath());
            env.put("TMPDIR", getCacheDir().getPath());
            if (helperPort > 0) {
                env.put("KYNEX_HTTP_HELPER", "127.0.0.1:" + helperPort);
            }
            b.directory(home);
            b.redirectErrorStream(true);
            b.redirectOutput(new File(getCacheDir(), "kynex.log"));
            kynex = b.start();
            String url = "http://127.0.0.1:" + port + "/";
            for (int tries = 0; tries < 150; tries++) {
                if (!kynex.isAlive()) throw new Exception("KYNEX ended (" + kynex.exitValue() + ")");
                if (answers(url)) {
                    runOnUiThread(() -> {
                        view.loadUrl(url);
                        view.setVisibility(View.VISIBLE);
                        note.setVisibility(View.GONE);
                    });
                    return;
                }
                Thread.sleep(200);
            }
            throw new Exception("KYNEX does not answer");
        } catch (Exception e) {
            runOnUiThread(() -> note.setText("KYNEX could not start:\n" + e.getMessage()));
        }
    }

    /**
     * Loopback HTTPS helper for KYNEX's release checker on Android (where
     * `/system/bin/curl` is absent), restricted strictly to GitHub release URLs.
     */
    private int startHttpHelper() {
        try {
            ServerSocket srv = new ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"));
            httpHelper = srv;
            Thread t = new Thread(() -> {
                while (!srv.isClosed()) {
                    try {
                        Socket client = srv.accept();
                        new Thread(() -> serveHelperClient(client), "kynex-http-req").start();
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
        return u != null && (
                u.startsWith("https://api.github.com/repos/MinaryHub/Kynex/")
                || u.startsWith("https://github.com/MinaryHub/Kynex/")
                || u.startsWith("https://objects.githubusercontent.com/")
                || u.startsWith("https://release-assets.githubusercontent.com/")
        );
    }

    private static void serveHelperClient(Socket client) {
        try (Socket s = client) {
            s.setSoTimeout(60_000);
            BufferedReader in = new BufferedReader(new InputStreamReader(s.getInputStream(), StandardCharsets.UTF_8));
            OutputStream out = s.getOutputStream();
            String line = in.readLine();
            if (line == null) return;
            int sp = line.indexOf(' ');
            int sec = 30;
            String target = line.trim();
            if (sp > 0) {
                try { sec = Math.max(5, Math.min(1800, Integer.parseInt(line.substring(0, sp).trim()))); }
                catch (NumberFormatException ignored) {}
                target = line.substring(sp + 1).trim();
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
                    c = (HttpURLConnection) new URL(current).openConnection();
                    c.setInstanceFollowRedirects(false);
                    c.setConnectTimeout(20_000);
                    c.setReadTimeout(sec * 1000);
                    c.setRequestProperty("User-Agent", "KYNEX");
                    c.setRequestProperty("Accept", "application/vnd.github+json, application/octet-stream");
                    int code = c.getResponseCode();
                    if (code >= 300 && code < 400) {
                        String loc = c.getHeaderField("Location");
                        c.disconnect();
                        if (!allowedUpdateUrl(loc)) {
                            out.write("ERR redirect blocked\n".getBytes(StandardCharsets.UTF_8));
                            out.flush();
                            return;
                        }
                        current = loc;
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
    protected void onActivityResult(int request, int result, Intent data) {
        if (request != PICK_FILE || picking == null) return;
        Uri[] files = result == RESULT_OK && data != null && data.getData() != null ? new Uri[] {data.getData()} : null;
        picking.onReceiveValue(files);
        picking = null;
    }

    @Override
    protected void onDestroy() {
        // KYNEX ends with its window: it saves the project as it goes.
        if (httpHelper != null) {
            try { httpHelper.close(); } catch (Exception ignored) {}
        }
        if (kynex != null) kynex.destroy();
        if (view != null) view.destroy();
        super.onDestroy();
    }
}
