package dev.seadive.helper;

import android.accessibilityservice.AccessibilityService;
import android.content.Intent;
import android.content.pm.ResolveInfo;
import android.graphics.Bitmap;
import android.graphics.Path;
import android.graphics.Rect;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.Base64;
import android.util.DisplayMetrics;
import android.view.WindowManager;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.Toast;
import java.io.ByteArrayOutputStream;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.ArrayDeque;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executor;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * Sees and uses the phone for the computer that has the code. It is built with old
 * tools that are free everywhere, so newer parts of Android (gestures, pictures of
 * the screen) are called by name.
 */
public class Hands extends AccessibilityService implements Line.Work {
    static final int PORT = 8771;
    static volatile Hands now;
    volatile boolean busy;
    private Line line;
    private final Handler main = new Handler(Looper.getMainLooper());
    /** Texts of new notifications, for one-time codes. Kept in memory for 15 minutes. */
    private final ArrayDeque<Object[]> news = new ArrayDeque<>();

    @Override protected void onServiceConnected() {
        now = this;
        listen();
    }

    synchronized void listen() {
        if (line != null) line.close();
        try {
            line = new Line(PORT, Main.code(this), this);
        } catch (Exception e) {
            line = null;
        }
    }

    @Override public void onDestroy() {
        now = null;
        if (line != null) line.close();
        super.onDestroy();
    }

    @Override public void onInterrupt() { }

    @Override public void onAccessibilityEvent(AccessibilityEvent e) {
        if (e.getEventType() != AccessibilityEvent.TYPE_NOTIFICATION_STATE_CHANGED) return;
        StringBuilder s = new StringBuilder();
        for (CharSequence c : e.getText()) s.append(c).append(' ');
        if (s.length() == 0) return;
        synchronized (news) {
            news.addFirst(new Object[] {System.currentTimeMillis(), s.toString().trim()});
            while (news.size() > 20) news.removeLast();
        }
    }

    @Override public void connected(final boolean on) {
        busy = on;
        if (!on) return;
        main.post(new Runnable() {
            @Override public void run() {
                Toast.makeText(Hands.this, R.string.using, Toast.LENGTH_LONG).show();
            }
        });
    }

    @Override public String answer(String request) throws Exception {
        JSONObject q = new JSONObject(request), r = new JSONObject();
        switch (q.getString("do")) {
            case "hello": {
                DisplayMetrics m = size();
                r.put("w", m.widthPixels).put("h", m.heightPixels).put("api", Build.VERSION.SDK_INT)
                    .put("phone", Build.MANUFACTURER + " " + Build.MODEL);
                break;
            }
            case "tree": tree(r, q.optInt("limit", 150)); break;
            case "screen": r.put("jpeg", Base64.encodeToString(picture(), Base64.NO_WRAP)); break;
            case "swipe":
                swipe(q.getInt("x"), q.getInt("y"), q.getInt("x2"), q.getInt("y2"), q.optInt("ms", 60));
                break;
            case "type": type(q.getString("text")); break;
            case "key": key(q.getString("key")); break;
            case "open": open(q.getString("what")); break;
            case "news": {
                JSONArray a = new JSONArray();
                synchronized (news) {
                    for (Object[] n : news) {
                        if (System.currentTimeMillis() - (Long) n[0] < 15 * 60_000) a.put(n[1]);
                    }
                }
                r.put("news", a);
                break;
            }
            default: throw new Exception("unknown command");
        }
        return r.toString();
    }

    private DisplayMetrics size() {
        DisplayMetrics m = new DisplayMetrics();
        ((WindowManager) getSystemService(WINDOW_SERVICE)).getDefaultDisplay().getRealMetrics(m);
        return m;
    }

    private void tree(JSONObject r, int limit) throws Exception {
        AccessibilityNodeInfo root = getRootInActiveWindow();
        JSONArray a = new JSONArray();
        if (root != null) {
            r.put("app", String.valueOf(root.getPackageName()));
            walk(root, a, limit, 0);
        }
        AccessibilityNodeInfo f = findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
        r.put("secret", f != null && f.isPassword());
        r.put("nodes", a);
    }

    private void walk(AccessibilityNodeInfo n, JSONArray out, int limit, int depth) throws Exception {
        if (n == null || depth > 60 || out.length() >= limit) return;
        if (n.isVisibleToUser()) {
            // What is in a password field stays on the phone.
            String text = n.isPassword() || n.getText() == null ? "" : n.getText().toString();
            String about = n.getContentDescription() == null ? "" : n.getContentDescription().toString();
            boolean use = n.isClickable() || n.isLongClickable() || n.isCheckable() || n.isEditable();
            Rect b = new Rect();
            n.getBoundsInScreen(b);
            if ((use || !text.trim().isEmpty() || !about.trim().isEmpty()) && b.width() > 3 && b.height() > 3) {
                String id = n.getViewIdResourceName();
                out.put(new JSONObject().put("text", text.length() > 200 ? text.substring(0, 200) : text)
                    .put("about", about.length() > 200 ? about.substring(0, 200) : about).put("id", id == null ? "" : id)
                    .put("class", n.isPassword() ? "password" : String.valueOf(n.getClassName()))
                    .put("x", b.left).put("y", b.top).put("w", b.width()).put("h", b.height()).put("on", n.isEnabled()));
            }
        }
        for (int i = 0; i < n.getChildCount(); i++) walk(n.getChild(i), out, limit, depth + 1);
    }

    /** dispatchGesture, Android 7 and later. */
    private void swipe(int x, int y, int x2, int y2, int ms) throws Exception {
        Path p = new Path();
        p.moveTo(Math.max(0, x), Math.max(0, y));
        if (x != x2 || y != y2) p.lineTo(Math.max(0, x2), Math.max(0, y2));
        Class<?> g = Class.forName("android.accessibilityservice.GestureDescription");
        Class<?> stroke = Class.forName("android.accessibilityservice.GestureDescription$StrokeDescription");
        Class<?> maker = Class.forName("android.accessibilityservice.GestureDescription$Builder");
        long took = Math.max(1, Math.min(ms, 5000));
        Object s = stroke.getConstructor(Path.class, long.class, long.class).newInstance(p, 0L, took);
        Object b = maker.getConstructor().newInstance();
        maker.getMethod("addStroke", stroke).invoke(b, s);
        Class<?> back = Class.forName("android.accessibilityservice.AccessibilityService$GestureResultCallback");
        Object ok = AccessibilityService.class.getMethod("dispatchGesture", g, back, Handler.class)
            .invoke(this, maker.getMethod("build").invoke(b), null, null);
        if (!Boolean.TRUE.equals(ok)) throw new Exception("the phone did not take the touch");
        // The finger has to be up again before the next command.
        Thread.sleep(took + 40);
    }

    /** takeScreenshot, Android 11 and later. */
    private byte[] picture() throws Exception {
        if (Build.VERSION.SDK_INT < 30) throw new Exception("pictures of the screen need Android 11 or newer; use the cable for this phone");
        Exception why = null;
        for (int i = 0; i < 4; i++) {
            try {
                return shoot();
            } catch (Exception e) {
                // Android allows about three a second.
                why = e;
                Thread.sleep(400);
            }
        }
        throw why;
    }

    private byte[] shoot() throws Exception {
        final Object[] got = new Object[1];
        final CountDownLatch done = new CountDownLatch(1);
        Class<?> back = Class.forName("android.accessibilityservice.AccessibilityService$TakeScreenshotCallback");
        Object cb = Proxy.newProxyInstance(back.getClassLoader(), new Class<?>[] {back}, new InvocationHandler() {
            @Override public Object invoke(Object me, Method m, Object[] a) {
                if (m.getName().equals("hashCode")) return 1;
                if (m.getName().equals("equals")) return me == a[0];
                if (m.getName().equals("toString")) return "picture";
                got[0] = a[0];
                done.countDown();
                return null;
            }
        });
        Executor here = new Executor() {
            @Override public void execute(Runnable r) {
                r.run();
            }
        };
        AccessibilityService.class.getMethod("takeScreenshot", int.class, Executor.class, back).invoke(this, 0, here, cb);
        if (!done.await(5, TimeUnit.SECONDS)) throw new Exception("the phone gave no picture");
        if (got[0] instanceof Integer) throw new Exception("this app does not allow pictures of the screen (reason " + got[0] + ")");
        Object buf = got[0].getClass().getMethod("getHardwareBuffer").invoke(got[0]);
        Object space = got[0].getClass().getMethod("getColorSpace").invoke(got[0]);
        Class<?> hb = Class.forName("android.hardware.HardwareBuffer"), cs = Class.forName("android.graphics.ColorSpace");
        Bitmap hard = (Bitmap) Bitmap.class.getMethod("wrapHardwareBuffer", hb, cs).invoke(null, buf, space);
        Bitmap soft = hard.copy(Bitmap.Config.ARGB_8888, false);
        hb.getMethod("close").invoke(buf);
        ByteArrayOutputStream o = new ByteArrayOutputStream();
        soft.compress(Bitmap.CompressFormat.JPEG, 82, o);
        soft.recycle();
        return o.toByteArray();
    }

    private AccessibilityNodeInfo field() throws Exception {
        AccessibilityNodeInfo f = findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
        if (f == null || !f.isEditable()) throw new Exception("no text field is chosen; tap one first");
        return f;
    }

    private static boolean hint(AccessibilityNodeInfo f) {
        try {
            return Boolean.TRUE.equals(AccessibilityNodeInfo.class.getMethod("isShowingHintText").invoke(f));
        } catch (Exception e) {
            return false;
        }
    }

    private void set(AccessibilityNodeInfo f, String text, int cursor) throws Exception {
        Bundle b = new Bundle();
        b.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text);
        if (!f.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, b)) throw new Exception("this field takes no text");
        Bundle c = new Bundle();
        c.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, cursor);
        c.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, cursor);
        f.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, c);
    }

    private void type(String t) throws Exception {
        AccessibilityNodeInfo f = field();
        // A password cannot be read back, so typing into one replaces it.
        String old = f.isPassword() || f.getText() == null || hint(f) ? "" : f.getText().toString();
        int a = f.getTextSelectionStart(), b = f.getTextSelectionEnd();
        if (a < 0 || b < 0 || a > old.length() || b > old.length()) a = b = old.length();
        int from = Math.min(a, b), to = Math.max(a, b);
        set(f, old.substring(0, from) + t + old.substring(to), from + t.length());
    }

    private void key(String k) throws Exception {
        Integer all = k.equals("back") ? Integer.valueOf(GLOBAL_ACTION_BACK) : k.equals("home") ? Integer.valueOf(GLOBAL_ACTION_HOME)
            : k.equals("recents") ? Integer.valueOf(GLOBAL_ACTION_RECENTS) : k.equals("notifications") ? Integer.valueOf(GLOBAL_ACTION_NOTIFICATIONS) : null;
        if (all != null) {
            if (!performGlobalAction(all)) throw new Exception("the phone refused " + k);
            return;
        }
        AccessibilityNodeInfo f = field();
        int len = f.getText() == null || hint(f) ? 0 : f.getText().length();
        switch (k) {
            case "enter":
                // ACTION_IME_ENTER, Android 11 and later: search, send or next, as the keyboard would.
                if (Build.VERSION.SDK_INT >= 30 && f.performAction(0x01020054)) return;
                type("\n");
                return;
            case "backspace": {
                if (len == 0) return;
                if (f.isPassword()) { set(f, "", 0); return; }
                String old = f.getText().toString();
                int a = f.getTextSelectionStart(), b = f.getTextSelectionEnd();
                if (a < 0 || b < 0) a = b = len;
                int from = Math.min(a, b), to = Math.max(a, b);
                if (from == to) from = from == 0 ? 0 : old.offsetByCodePoints(from, -1);
                set(f, old.substring(0, from) + old.substring(to), from);
                return;
            }
            case "select_all": {
                Bundle c = new Bundle();
                c.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, 0);
                c.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, len);
                f.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, c);
                return;
            }
            case "copy": f.performAction(AccessibilityNodeInfo.ACTION_COPY); return;
            case "cut": f.performAction(AccessibilityNodeInfo.ACTION_CUT); return;
            case "paste": f.performAction(AccessibilityNodeInfo.ACTION_PASTE); return;
            default: throw new Exception("there is no key " + k + " here");
        }
    }

    private void open(String what) throws Exception {
        Intent i;
        if (what.contains("://")) {
            Uri u = Uri.parse(what);
            String s = String.valueOf(u.getScheme()).toLowerCase(java.util.Locale.ROOT);
            // Only things a link on a page could open too.
            if (s.equals("file") || s.equals("content") || s.equals("intent")) throw new Exception("that is not a link");
            i = new Intent(Intent.ACTION_VIEW, u);
        } else {
            i = getPackageManager().getLaunchIntentForPackage(what);
            if (i == null) {
                Intent all = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
                for (ResolveInfo r : getPackageManager().queryIntentActivities(all, 0)) {
                    String name = String.valueOf(r.loadLabel(getPackageManager()));
                    if (name.equalsIgnoreCase(what)) i = getPackageManager().getLaunchIntentForPackage(r.activityInfo.packageName);
                }
            }
            if (i == null) throw new Exception("there is no app called " + what);
        }
        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        startActivity(i);
    }
}
