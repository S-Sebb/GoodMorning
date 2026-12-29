package me.love765.goodmorning;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.json.JSONObject;
import org.junit.Test;

import java.io.BufferedReader;
import java.io.Closeable;
import java.io.File;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.atomic.AtomicInteger;

public class UpdatesTest {
    private interface ReqHandler {
        void handle(String path, Map<String, String> headers, OutputStream out) throws IOException;
    }

    private static final class LoopbackServer implements Closeable {
        private final ServerSocket socket;
        private final Thread thread;

        LoopbackServer(ReqHandler handler) throws IOException {
            socket = new ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"));
            thread = new Thread(() -> {
                while (!socket.isClosed()) {
                    try (Socket client = socket.accept()) {
                        client.setSoTimeout(5000);
                        BufferedReader reader = new BufferedReader(
                                new InputStreamReader(client.getInputStream(), StandardCharsets.ISO_8859_1));
                        String requestLine = reader.readLine();
                        if (requestLine == null || requestLine.isEmpty()) continue;
                        String[] parts = requestLine.split(" ");
                        String path = parts.length >= 2 ? parts[1] : "/";
                        Map<String, String> headers = new HashMap<>();
                        for (String line; (line = reader.readLine()) != null && !line.isEmpty(); ) {
                            int colon = line.indexOf(':');
                            if (colon > 0) {
                                headers.put(
                                        line.substring(0, colon).trim().toLowerCase(Locale.US),
                                        line.substring(colon + 1).trim());
                            }
                        }
                        OutputStream out = client.getOutputStream();
                        handler.handle(path, headers, out);
                        out.flush();
                    } catch (IOException ignored) {
                        if (socket.isClosed()) return;
                    }
                }
            });
            thread.setDaemon(true);
            thread.start();
        }

        int port() {
            return socket.getLocalPort();
        }

        @Override
        public void close() throws IOException {
            socket.close();
            try {
                thread.join(2000);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
        }
    }

    private static void writeResponse(
            OutputStream out,
            String status,
            String extraHeaders,
            int contentLength,
            byte[] body,
            int offset,
            int sendLen) throws IOException {
        String head = "HTTP/1.1 " + status + "\r\n"
                + extraHeaders
                + "Content-Length: " + contentLength + "\r\n"
                + "Connection: close\r\n\r\n";
        out.write(head.getBytes(StandardCharsets.ISO_8859_1));
        if (sendLen > 0) {
            out.write(body, offset, sendLen);
        }
    }

    private static JSONObject release(int code, String apk) throws Exception {
        return new JSONObject().put("code", code).put("name", "0." + code).put("apk", apk);
    }

    private static byte[] fakeApk(int size, byte fill) {
        byte[] data = new byte[size];
        data[0] = 'P';
        data[1] = 'K';
        for (int i = 2; i < size; i++) {
            data[i] = (byte) ((fill + i) & 0xFF);
        }
        return data;
    }

    @Test
    public void offersOnlyAHigherBuildWithAGitHubApk() throws Exception {
        Updates.Release newer = Updates.newer(release(6, "https://github.com/S-Sebb/GoodMorning/releases/download/android-v6/GoodMorning-0.6.apk"), 5);
        assertEquals(6, newer.code);
        assertEquals("0.6", newer.name);
        assertNull(Updates.newer(release(5, "https://github.com/S-Sebb/GoodMorning/releases/download/android-v5/GoodMorning-0.5.apk"), 5));
        assertNull(Updates.newer(release(6, "https://github.com/x/GoodMorning.apk"), 5));
        assertNull(Updates.newer(release(6, "https://github.com/OtherUser/GoodMorning/releases/download/v6/GoodMorning.apk"), 5));
        assertNull(Updates.newer(release(6, "https://github.com/S-Sebb/OtherRepo/releases/download/v6/GoodMorning.apk"), 5));
        assertNull(Updates.newer(release(6, "https://github.com/S-Sebb/GoodMorning/releases/../../evil/repo/GoodMorning.apk"), 5));
        assertNull(Updates.newer(release(6, "https://evil.test/GoodMorning.apk"), 5));
        assertNull(Updates.newer(release(6, "https://github.com/S-Sebb/GoodMorning/releases/download/android-v6/notes.txt"), 5));
        assertNull(Updates.newer(new JSONObject(), 5));  // The server knows no release yet.
    }

    @Test
    public void downloadCandidatesPreferServerBeforeGitHub() {
        String gh = "https://github.com/S-Sebb/GoodMorning/releases/download/android-v26/GoodMorning-0.24.apk";
        assertEquals(
                Arrays.asList("https://gm.love765.me/app/download", gh),
                Updates.downloadCandidates("https://gm.love765.me/", gh));
        assertEquals(Collections.singletonList(gh), Updates.downloadCandidates(null, gh));
    }

    @Test
    public void downloadWithResumeContinuesAcrossTruncatedStream() throws Exception {
        byte[] payload = fakeApk(2000, (byte) 7);
        AtomicInteger calls = new AtomicInteger();
        File dir = Files.createTempDirectory("gm-upd-resume").toFile();
        try (LoopbackServer server = new LoopbackServer((path, headers, out) -> {
            int n = calls.incrementAndGet();
            if (n == 1) {
                writeResponse(
                        out,
                        "200 OK",
                        "ETag: \"apk-v1\"\r\nX-GoodMorning-App-Code: 26\r\n",
                        payload.length,
                        payload,
                        0,
                        700);
            } else {
                assertEquals("bytes=700-", headers.get("range"));
                assertEquals("\"apk-v1\"", headers.get("if-range"));
                writeResponse(
                        out,
                        "206 Partial Content",
                        "ETag: \"apk-v1\"\r\nX-GoodMorning-App-Code: 26\r\nContent-Range: bytes 700-"
                                + (payload.length - 1) + "/" + payload.length + "\r\n",
                        payload.length - 700,
                        payload,
                        700,
                        payload.length - 700);
            }
        })) {
            String url = "http://127.0.0.1:" + server.port() + "/app/download";
            File part = new File(dir, "update.part");
            File etag = new File(dir, "update.etag");
            List<Integer> progress = new ArrayList<>();
            UpdateActivity.downloadWithResume(Collections.singletonList(url), 26, part, etag, progress::add, new long[]{0L});
            assertEquals(2, calls.get());
            assertArrayEquals(payload, Files.readAllBytes(part.toPath()));
            assertTrue(progress.size() >= 2);
            for (int i = 1; i < progress.size(); i++) {
                assertTrue(progress.get(i) >= progress.get(i - 1));
            }
            assertEquals(Integer.valueOf(100), progress.get(progress.size() - 1));
        } finally {
            for (File f : dir.listFiles()) f.delete();
            dir.delete();
        }
    }

    @Test
    public void downloadWithResumeSkipsStaleServerCopyAndFallsBack() throws Exception {
        byte[] payload = fakeApk(512, (byte) 3);
        File dir = Files.createTempDirectory("gm-upd-fallback").toFile();
        try (LoopbackServer server = new LoopbackServer((path, headers, out) -> {
            if ("/app/download".equals(path)) {
                writeResponse(out, "200 OK", "X-GoodMorning-App-Code: 25\r\n", payload.length, payload, 0, payload.length);
            } else {
                writeResponse(out, "200 OK", "ETag: \"gh-v26\"\r\n", payload.length, payload, 0, payload.length);
            }
        })) {
            int port = server.port();
            File part = new File(dir, "update.part");
            File etag = new File(dir, "update.etag");
            UpdateActivity.downloadWithResume(
                    Arrays.asList("http://127.0.0.1:" + port + "/app/download", "http://127.0.0.1:" + port + "/github.apk"),
                    26,
                    part,
                    etag,
                    null,
                    new long[]{0L});
            assertArrayEquals(payload, Files.readAllBytes(part.toPath()));
        } finally {
            for (File f : dir.listFiles()) f.delete();
            dir.delete();
        }
    }

    @Test
    public void downloadWithResumeRestartsCleanlyWhenEtagChanges() throws Exception {
        byte[] oldPayload = fakeApk(1000, (byte) 1);
        byte[] newPayload = fakeApk(1200, (byte) 9);
        File dir = Files.createTempDirectory("gm-upd-etag").toFile();
        try (LoopbackServer server = new LoopbackServer((path, headers, out) -> {
            assertEquals("bytes=400-", headers.get("range"));
            assertEquals("\"old-etag\"", headers.get("if-range"));
            writeResponse(out, "200 OK", "ETag: \"new-etag\"\r\n", newPayload.length, newPayload, 0, newPayload.length);
        })) {
            String url = "http://127.0.0.1:" + server.port() + "/app/download";
            File part = new File(dir, "update.part");
            File etag = new File(dir, "update.etag");
            Files.write(part.toPath(), Arrays.copyOf(oldPayload, 400));
            Files.write(etag.toPath(), (url + "\n\"old-etag\"").getBytes(StandardCharsets.UTF_8));
            UpdateActivity.downloadWithResume(Collections.singletonList(url), 26, part, etag, null, new long[]{0L});
            assertArrayEquals(newPayload, Files.readAllBytes(part.toPath()));
        } finally {
            for (File f : dir.listFiles()) f.delete();
            dir.delete();
        }
    }
}
