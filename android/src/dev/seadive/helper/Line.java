package dev.seadive.helper;

import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.concurrent.atomic.AtomicInteger;
import javax.crypto.Cipher;
import javax.crypto.Mac;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/**
 * The encrypted line to the computer. The phone says 16 random bytes; both sides
 * make one key per direction from them and the code. Every message is AES-GCM with
 * its number as nonce, so nothing can be read, changed, repeated or left out, and a
 * recording is of no use later. Plain Java, so it is tested without a phone.
 */
public final class Line {
    public interface Work {
        String answer(String request) throws Exception;

        void connected(boolean on);
    }

    private final ServerSocket server;
    private final byte[] secret;
    private final Work work;
    private final AtomicInteger guests = new AtomicInteger();
    /** Connections that have shown the code, oldest first. */
    private final java.util.ArrayDeque<Socket> known = new java.util.ArrayDeque<>();

    public Line(int port, String code, Work work) throws Exception {
        this.server = new ServerSocket(port, 8);
        this.secret = secret(code);
        this.work = work;
        Thread t = new Thread("seadive-line") {
            @Override public void run() {
                listen();
            }
        };
        t.setDaemon(true);
        t.start();
    }

    public int port() {
        return server.getLocalPort();
    }

    public void close() {
        try {
            server.close();
        } catch (IOException e) { /* closed is closed */ }
        synchronized (known) {
            for (Socket s : known) shut(s);
        }
    }

    private static void shut(Socket s) {
        try {
            s.close();
        } catch (IOException e) { /* closed is closed */ }
    }

    /** 16 letters and digits that cannot be mixed up. */
    public static String newCode() {
        String abc = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        SecureRandom r = new SecureRandom();
        StringBuilder s = new StringBuilder();
        for (int i = 0; i < 16; i++) {
            if (i > 0 && i % 4 == 0) s.append('-');
            s.append(abc.charAt(r.nextInt(abc.length())));
        }
        return s.toString();
    }

    static byte[] secret(String code) throws Exception {
        String c = code.toUpperCase(java.util.Locale.ROOT).replaceAll("[^A-Z0-9]", "");
        return MessageDigest.getInstance("SHA-256").digest(("seadive phone " + c).getBytes("UTF-8"));
    }

    static SecretKeySpec key(byte[] secret, byte[] hello, String way) throws Exception {
        Mac m = Mac.getInstance("HmacSHA256");
        m.init(new SecretKeySpec(secret, "HmacSHA256"));
        m.update(hello);
        return new SecretKeySpec(m.doFinal(way.getBytes("UTF-8")), "AES");
    }

    static byte[] crypt(int mode, SecretKeySpec k, long n, byte[] data) throws Exception {
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(mode, k, new GCMParameterSpec(128, ByteBuffer.allocate(12).putInt(0).putLong(n).array()));
        return c.doFinal(data);
    }

    private void listen() {
        while (!server.isClosed()) {
            final Socket s;
            try {
                s = server.accept();
            } catch (IOException e) {
                return;
            }
            // Strangers cannot use up the phone by knocking a lot.
            if (guests.incrementAndGet() > 4) {
                guests.decrementAndGet();
                shut(s);
                continue;
            }
            Thread t = new Thread("seadive-guest") {
                @Override public void run() {
                    try {
                        talk(s);
                    } catch (Exception e) {
                        // A wrong code, noise or a lost connection: nothing is said back.
                    }
                    shut(s);
                    boolean had, left;
                    synchronized (known) {
                        had = known.remove(s);
                        left = known.isEmpty();
                    }
                    if (!had) guests.decrementAndGet();
                    else if (left) work.connected(false);
                }
            };
            t.setDaemon(true);
            t.start();
        }
    }

    private void talk(Socket s) throws Exception {
        s.setSoTimeout(10_000);
        s.setTcpNoDelay(true);
        DataInputStream in = new DataInputStream(new java.io.BufferedInputStream(s.getInputStream()));
        DataOutputStream out = new DataOutputStream(new java.io.BufferedOutputStream(s.getOutputStream()));
        byte[] hello = new byte[16];
        new SecureRandom().nextBytes(hello);
        out.write(hello);
        out.flush();
        SecretKeySpec theirs = key(secret, hello, "computer"), ours = key(secret, hello, "phone");
        for (long n = 0; ; n++) {
            int len = in.readInt();
            if (len < 16 || len > (n == 0 ? 4096 : 1 << 20)) return;
            byte[] data = new byte[len];
            in.readFully(data);
            String ask = new String(crypt(Cipher.DECRYPT_MODE, theirs, n, data), "UTF-8");
            if (n == 0) {
                // This one has the code, so it no longer counts as a stranger. An old
                // connection that got stuck makes room for a new one.
                guests.decrementAndGet();
                boolean first;
                synchronized (known) {
                    first = known.isEmpty();
                    known.addLast(s);
                    if (known.size() > 4) shut(known.peekFirst());
                }
                s.setSoTimeout(15 * 60_000);
                if (first) work.connected(true);
            }
            String reply;
            try {
                reply = work.answer(ask);
            } catch (Exception e) {
                String why = String.valueOf(e.getMessage()).replaceAll("[\\\\\"\\p{Cntrl}]", " ");
                reply = "{\"error\":\"" + why + "\"}";
            }
            byte[] r = crypt(Cipher.ENCRYPT_MODE, ours, n, reply.getBytes("UTF-8"));
            out.writeInt(r.length);
            out.write(r);
            out.flush();
        }
    }
}
