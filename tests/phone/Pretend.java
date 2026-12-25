import dev.seadive.helper.Line;

/** A phone for tests: the real line of the app, with a pretend screen behind it. */
public class Pretend {
    public static void main(String[] a) throws Exception {
        System.setOut(new java.io.PrintStream(new java.io.FileOutputStream(java.io.FileDescriptor.out), true, "UTF-8"));
        java.awt.image.BufferedImage img = new java.awt.image.BufferedImage(400, 800, java.awt.image.BufferedImage.TYPE_INT_RGB);
        java.io.ByteArrayOutputStream o = new java.io.ByteArrayOutputStream();
        javax.imageio.ImageIO.write(img, "jpg", o);
        final String jpeg = java.util.Base64.getEncoder().encodeToString(o.toByteArray());
        Line l = new Line(0, a[0], new Line.Work() {
            @Override public String answer(String q) throws Exception {
                System.out.println("got " + q);
                if (q.contains("\"hello\"")) return "{\"w\":400,\"h\":800,\"phone\":\"Pretend 1\"}";
                if (q.contains("\"screen\"")) return "{\"jpeg\":\"" + jpeg + "\"}";
                if (q.contains("\"tree\"")) return "{\"app\":\"com.x\",\"secret\":false,\"nodes\":[{\"text\":\"Send\",\"about\":\"\",\"id\":\"\",\"class\":\"android.widget.Button\",\"x\":100,\"y\":200,\"w\":80,\"h\":40,\"on\":true}]}";
                if (q.contains("\"news\"")) return "{\"news\":[\"Your code is 481516\"]}";
                if (q.contains("nothing here")) throw new Exception("there is no app called \"nothing here\"");
                return "{}";
            }
            @Override public void connected(boolean on) {
                System.out.println("connected " + on);
            }
        });
        System.out.println("port " + l.port());
        Thread.sleep(120_000);
    }
}
