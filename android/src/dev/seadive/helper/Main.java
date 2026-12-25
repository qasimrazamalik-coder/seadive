package dev.seadive.helper;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Typeface;
import android.os.Bundle;
import android.os.Handler;
import android.provider.Settings;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.util.Collections;

/** The one page: how to turn it on, and what to type on the computer. */
public class Main extends Activity {
    private TextView state, address, code;
    private final Handler tick = new Handler();

    static String code(Context c) {
        SharedPreferences p = c.getSharedPreferences("line", MODE_PRIVATE);
        String s = p.getString("code", null);
        if (s == null) {
            s = Line.newCode();
            p.edit().putString("code", s).apply();
        }
        return s;
    }

    static String wifi() {
        try {
            for (NetworkInterface n : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                if (!n.isUp() || n.isLoopback() || !n.getName().matches("(wlan|swlan|ap|eth).*")) continue;
                for (InetAddress a : Collections.list(n.getInetAddresses())) {
                    if (a instanceof Inet4Address) return a.getHostAddress();
                }
            }
        } catch (Exception e) { /* no network */ }
        return null;
    }

    private TextView text(LinearLayout to, String s, float size, boolean bold) {
        TextView t = new TextView(this);
        t.setText(s);
        t.setTextSize(size);
        if (bold) t.setTypeface(Typeface.DEFAULT_BOLD);
        int p = (int) (8 * getResources().getDisplayMetrics().density);
        t.setPadding(0, p, 0, p);
        to.addView(t);
        return t;
    }

    @Override public void onCreate(Bundle b) {
        super.onCreate(b);
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.VERTICAL);
        int p = (int) (22 * getResources().getDisplayMetrics().density);
        l.setPadding(p, p, p, p);
        ScrollView v = new ScrollView(this);
        v.setFitsSystemWindows(true);
        v.addView(l);
        text(l, getString(R.string.intro), 17, false);
        state = text(l, "", 19, true);
        text(l, getString(R.string.step1), 17, true);
        Button open = new Button(this);
        open.setText(R.string.open);
        open.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View x) {
                startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS));
            }
        });
        l.addView(open);
        text(l, getString(R.string.step2), 17, true);
        address = text(l, "", 22, true);
        code = text(l, "", 22, true);
        address.setTextIsSelectable(true);
        code.setTextIsSelectable(true);
        Button fresh = new Button(this);
        fresh.setText(R.string.fresh);
        fresh.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View x) {
                getSharedPreferences("line", MODE_PRIVATE).edit().putString("code", Line.newCode()).commit();
                Hands h = Hands.now;
                if (h != null) h.listen();
                show();
            }
        });
        l.addView(fresh);
        text(l, getString(R.string.warn), 14, false);
        setContentView(v);
    }

    private void show() {
        Hands h = Hands.now;
        state.setText(h == null ? R.string.off : h.busy ? R.string.busy : R.string.on);
        String ip = wifi();
        address.setText(ip == null ? getString(R.string.nowifi) : getString(R.string.address) + ": \u2066" + ip + "\u2069");
        code.setText(getString(R.string.code) + ": \u2066" + code(this) + "\u2069");
    }

    private final Runnable again = new Runnable() {
        @Override public void run() {
            show();
            tick.postDelayed(this, 1500);
        }
    };

    @Override protected void onResume() {
        super.onResume();
        again.run();
    }

    @Override protected void onPause() {
        super.onPause();
        tick.removeCallbacks(again);
    }
}
