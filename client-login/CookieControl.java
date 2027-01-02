package astral.login;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.util.AtomicFile;
import android.webkit.CookieManager;
import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import org.json.JSONObject;

/** Installs an explicitly supplied session using the platform cookie API. Never logs credentials. */
public final class CookieControl extends ContentProvider {
    @Override public boolean onCreate() { return true; }
    @SuppressWarnings("deprecation") private boolean authorized() {
        int uid = Binder.getCallingUid();
        if (uid == Process.myUid()) return true;
        try {
            PackageManager pm = getContext().getPackageManager();
            String[] names = pm.getPackagesForUid(uid);
            if (names == null) return false;
            for (String name : names) if ("com.monke.tool".equals(name)) {
                Signature[] signatures = pm.getPackageInfo(name, PackageManager.GET_SIGNATURES).signatures;
                if (signatures == null || signatures.length != 1) return false;
                byte[] hash = MessageDigest.getInstance("SHA-256").digest(signatures[0].toByteArray());
                StringBuilder hex = new StringBuilder();
                for (byte b : hash) { hex.append("0123456789abcdef".charAt((b & 255) >>> 4)); hex.append("0123456789abcdef".charAt(b & 15)); }
                return LoginPin.MONKE_SHA256.equals(hex.toString());
            }
        } catch (Exception ignored) { }
        return false;
    }
    @Override public synchronized Bundle call(String method, String arg, Bundle extras) {
        if (!authorized()) throw new SecurityException("Untrusted login caller");
        Bundle result = new Bundle();
        if ("support".equals(method)) { result.putBoolean("supported", true); return result; }
        if (!"login".equals(method) || extras == null) throw new IllegalArgumentException("Unsupported login request");
        String cookie = extras.getString("cookie", "");
        long id = extras.getLong("id", 0);
        String name = extras.getString("name", "");
        String display = extras.getString("displayName", name);
        if (id <= 0 || name.isEmpty() || name.length() > 100 || cookie.length() < 32 || cookie.length() > 16384 ||
            !cookie.chars().allMatch(c -> c >= 33 && c <= 126 && c != ';' && c != ',' && c != '"' && c != '\\')) {
            result.putString("error", "Invalid session input"); return result;
        }
        if (Looper.myLooper() == Looper.getMainLooper()) { result.putString("error", "Login requires a worker thread"); return result; }
        CountDownLatch done = new CountDownLatch(1);
        AtomicBoolean active = new AtomicBoolean(true);
        new Handler(Looper.getMainLooper()).post(() -> {
            if (!active.get()) return;
            try {
                CookieManager manager = CookieManager.getInstance();
                manager.setAcceptCookie(true);
                manager.removeAllCookies(removed -> {
                    if (!active.get()) return;
                    manager.setCookie("https://www.roblox.com/", ".ROBLOSECURITY=" + cookie + "; Domain=.roblox.com; Path=/; Secure; HttpOnly; Max-Age=31536000", accepted -> {
                    try {
                        if (!active.get()) return;
                        if (!Boolean.TRUE.equals(accepted)) throw new IllegalStateException();
                        manager.flush();
                        writeIdentity(id, name, display);
                        result.putBoolean("saved", true);
                    } catch (Exception ignored) { result.putString("error", "Client could not save its login storage"); }
                    finally { done.countDown(); }
                    });
                });
            } catch (Exception ignored) { result.putString("error", "Client cookie service unavailable"); done.countDown(); }
        });
        try {
            if (!done.await(20, TimeUnit.SECONDS)) {
                active.set(false);
                Bundle timeout = new Bundle(); timeout.putString("error", "Client login storage timed out"); return timeout;
            }
        } catch (InterruptedException ignored) {
            active.set(false); Thread.currentThread().interrupt();
            Bundle interrupted = new Bundle(); interrupted.putString("error", "Login interrupted"); return interrupted;
        }
        return result;
    }
    private void writeIdentity(long id, String name, String display) throws Exception {
        File directory = new File(getContext().getFilesDir(), "appData/LocalStorage");
        if (!directory.isDirectory() && !directory.mkdirs()) throw new IllegalStateException();
        File file = new File(directory, "appStorage.json");
        JSONObject storage = file.isFile() ? new JSONObject(new String(Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8)) : new JSONObject();
        // Preserve unrelated settings. The cookie itself belongs in CookieManager.
        storage.put("UserId", storage.opt("UserId") instanceof Number ? id : Long.toString(id));
        storage.put("Username", name); storage.put("DisplayName", display);
        AtomicFile atomic = new AtomicFile(file);
        FileOutputStream output = null;
        try { output = atomic.startWrite(); output.write(storage.toString().getBytes(StandardCharsets.UTF_8)); atomic.finishWrite(output); }
        catch (Exception e) { if (output != null) atomic.failWrite(output); throw e; }
        if (!getContext().getSharedPreferences("prefs", 0).edit().putLong("userid_long", id).putString("username", name).putString("displayName", display).commit()) throw new IllegalStateException();
    }
    @Override public Cursor query(Uri u,String[] p,String s,String[] a,String o) { throw new UnsupportedOperationException(); }
    @Override public String getType(Uri u) { return null; }
    @Override public Uri insert(Uri u,ContentValues v) { throw new UnsupportedOperationException(); }
    @Override public int delete(Uri u,String s,String[] a) { throw new UnsupportedOperationException(); }
    @Override public int update(Uri u,ContentValues v,String s,String[] a) { throw new UnsupportedOperationException(); }
}
