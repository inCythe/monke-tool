package astral.render;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.Process;
import java.security.MessageDigest;

/** Prototype control endpoint. Loading this provider does not start a game. */
public final class RenderControl extends ContentProvider {
    private boolean loaded;
    private static native String nativeMode(boolean background, long leaseMs);
    private static native String nativeStatus();

    @Override public boolean onCreate() {
        try { System.loadLibrary("monke_visual_jobs"); loaded = true; }
        catch (LinkageError | SecurityException error) { loaded = false; }
        return true;
    }

    @SuppressWarnings("deprecation")
    private boolean authorized() {
        int uid = Binder.getCallingUid();
        if (uid == 0 || uid == Process.myUid()) return true;
        PackageManager pm = getContext().getPackageManager();
        String[] packages = pm.getPackagesForUid(uid);
        if (packages == null) return false;
        for (String name : packages) {
            if (!"com.monke.tool".equals(name)) continue;
            try {
                Signature[] signatures = pm.getPackageInfo(name, PackageManager.GET_SIGNATURES).signatures;
                if (signatures == null || signatures.length != 1) return false;
                byte[] digest = MessageDigest.getInstance("SHA-256").digest(signatures[0].toByteArray());
                StringBuilder hex = new StringBuilder();
                for (byte b : digest) hex.append(String.format(java.util.Locale.ROOT, "%02x", b & 255));
                return RenderPin.MONKE_SHA256.equals(hex.toString());
            } catch (Exception error) { return false; }
        }
        return false;
    }

    @Override public Bundle call(String method, String arg, Bundle extras) {
        if (!authorized()) throw new SecurityException("Render control caller is not trusted");
        Bundle out = new Bundle();
        out.putBoolean("available", loaded);
        if (!loaded) return out;
        if ("mode".equals(method)) {
            // Missing or malformed requests restore normal drawing.
            boolean background = "background".equals(arg);
            out.putString("status", nativeMode(background, 6000));
        } else if ("status".equals(method)) {
            out.putString("status", nativeStatus());
        } else throw new IllegalArgumentException("Unknown render control method");
        return out;
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection, String[] args, String sort) { throw new UnsupportedOperationException(); }
    @Override public String getType(Uri uri) { return null; }
    @Override public Uri insert(Uri uri, ContentValues values) { throw new UnsupportedOperationException(); }
    @Override public int delete(Uri uri, String selection, String[] args) { throw new UnsupportedOperationException(); }
    @Override public int update(Uri uri, ContentValues values, String selection, String[] args) { throw new UnsupportedOperationException(); }
}
