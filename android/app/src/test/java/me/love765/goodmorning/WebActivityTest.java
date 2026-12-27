package me.love765.goodmorning;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.fail;

import org.junit.Test;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.InputStream;
import java.nio.file.Files;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;

public class WebActivityTest {
    @Test
    public void selectsClipDataForXiaomiSingleAndMultiplePickers() {
        // Xiaomi MIUI / HyperOS gallery often returns even a single photo in ClipData with data == null.
        assertEquals(Collections.singletonList("content://miui/1"),
                WebActivity.selectPicked(Collections.singletonList("content://miui/1"), null, false));
        assertEquals(Collections.singletonList("content://miui/1"),
                WebActivity.selectPicked(Collections.singletonList("content://miui/1"), null, true));
        // Multi-file selection keeps order, drops nulls and duplicates, and ignores mirrored single data.
        assertEquals(Arrays.asList("content://a/1", "content://a/2"),
                WebActivity.selectPicked(Arrays.asList(null, "content://a/1", "content://a/1", "content://a/2"),
                        "content://a/1", true));
        // Single-file inputs (such as avatar upload) cap to the first picked URI.
        assertEquals(Collections.singletonList("content://a/1"),
                WebActivity.selectPicked(Arrays.asList("content://a/1", "content://a/2"), null, false));
    }

    @Test
    public void fallsBackToSingleUriWhenClipDataIsAbsentOrEmpty() {
        assertEquals(Collections.singletonList("content://doc/1"),
                WebActivity.selectPicked(null, "content://doc/1", true));
        assertEquals(Collections.singletonList("content://doc/1"),
                WebActivity.selectPicked(Collections.emptyList(), "content://doc/1", true));
        assertEquals(Collections.singletonList("content://doc/1"),
                WebActivity.selectPicked(Collections.singletonList(null), "content://doc/1", false));
        assertEquals(Collections.emptyList(), WebActivity.selectPicked(null, null, true));
    }

    @Test
    public void normalizesAcceptTypesAndChoosesPrimaryMimeType() {
        Map<String, String> extMap = new HashMap<>();
        extMap.put("png", "image/png");
        extMap.put("jpg", "image/jpeg");

        // Unrestricted chat file inputs (<input type="file" multiple>).
        assertArrayEquals(new String[0], WebActivity.normalizeAcceptTypes(null, extMap::get));
        assertArrayEquals(new String[0], WebActivity.normalizeAcceptTypes(new String[] {""}, extMap::get));
        assertEquals("*/*", WebActivity.primaryMimeType(new String[0]));

        // Avatar upload (<input type="file" accept="image/png,image/jpeg,image/webp">).
        String[] avatar = WebActivity.normalizeAcceptTypes(
                new String[] {"image/png", "image/jpeg", "image/webp"}, extMap::get);
        assertArrayEquals(new String[] {"image/png", "image/jpeg", "image/webp"}, avatar);
        assertEquals("image/*", WebActivity.primaryMimeType(avatar));

        // Comma-separated string and file extensions.
        String[] fromComma = WebActivity.normalizeAcceptTypes(new String[] {" .PNG , .jpg "}, extMap::get);
        assertArrayEquals(new String[] {"image/png", "image/jpeg"}, fromComma);
        assertEquals("image/*", WebActivity.primaryMimeType(fromComma));

        // Mixed major types use */* as the primary type with EXTRA_MIME_TYPES carrying both.
        String[] mixed = WebActivity.normalizeAcceptTypes(new String[] {"image/png", "application/pdf"}, extMap::get);
        assertArrayEquals(new String[] {"image/png", "application/pdf"}, mixed);
        assertEquals("*/*", WebActivity.primaryMimeType(mixed));

        // Single MIME type uses itself directly.
        assertEquals("application/pdf", WebActivity.primaryMimeType(new String[] {"application/pdf"}));

        // Unknown extension or */* falls back to unrestricted */* so valid files are never hidden.
        assertArrayEquals(new String[0], WebActivity.normalizeAcceptTypes(new String[] {".unknown"}, extMap::get));
        assertArrayEquals(new String[0], WebActivity.normalizeAcceptTypes(new String[] {"image/png", "*/*"}, extMap::get));
    }

    @Test
    public void extractsOnlyHostSessionCookieForAuthWebActivity() {
        assertEquals("__Host-GoodMorning=abc123",
                AuthWebActivity.extractSessionCookie("GoodMorningLanguage=en; __Host-GoodMorning=abc123; GoodMorningColor=soft"));
        assertNull(AuthWebActivity.extractSessionCookie("GoodMorningLanguage=en; GoodMorningColor=soft"));
        assertNull(AuthWebActivity.extractSessionCookie("__Host-GoodMorning=; GoodMorningLanguage=en"));
        assertNull(AuthWebActivity.extractSessionCookie(null));
    }

    @Test
    public void authWebActivityValidatesServerOriginAgainstSavedServer() {
        assertEquals(
                "https://gm.love765.me",
                AuthWebActivity.resolveAllowedOrigin("HTTPS://GM.Love765.me/", "https://gm.love765.me", false));
        // Default :443 port normalizes to match Rust's normalize_origin.
        assertEquals(
                "https://gm.love765.me",
                AuthWebActivity.resolveAllowedOrigin("https://gm.love765.me:443", "https://gm.love765.me", false));
        assertEquals(
                "https://gm.love765.me",
                AuthWebActivity.resolveAllowedOrigin("https://gm.love765.me", "https://gm.love765.me:443", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin(null, "https://gm.love765.me", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("  ", "https://gm.love765.me", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("https://gm.love765.me", null, false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("https://evil.example", "https://gm.love765.me", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("https://gm.love765.me/login", "https://gm.love765.me", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("http://gm.love765.me", "https://gm.love765.me", false));
        // Loopback origins (including HTTPS loopback even if saved) are rejected in release builds.
        assertNull(AuthWebActivity.resolveAllowedOrigin("http://127.0.0.1:18792", "https://gm.love765.me", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("https://127.0.0.1", "https://127.0.0.1", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("https://localhost:8443", "https://localhost:8443", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("https://[::1]:8443", "https://[::1]:8443", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("https://10.0.2.2", "https://10.0.2.2", false));
        assertNull(AuthWebActivity.resolveAllowedOrigin("127.0.0.1", "https://127.0.0.1", false));
        // Loopback origins are permitted strictly in debug builds without path/userinfo.
        assertEquals(
                "http://127.0.0.1:18792",
                AuthWebActivity.resolveAllowedOrigin("HTTP://127.0.0.1:18792/", "https://gm.love765.me", true));
        assertEquals(
                "http://10.0.2.2:18792",
                AuthWebActivity.resolveAllowedOrigin("http://10.0.2.2:18792", null, true));
        assertEquals(
                "https://[::1]:8443",
                AuthWebActivity.resolveAllowedOrigin("https://[::1]:8443", null, true));
        assertNull(AuthWebActivity.resolveAllowedOrigin("http://127.0.0.1:18792/evil", null, true));
        assertNull(AuthWebActivity.resolveAllowedOrigin("http://user@127.0.0.1:18792", null, true));
    }

    @Test
    public void readBoundedBytesPrechecksSizeSpoolsUnknownAndCleansTempFiles() throws Exception {
        File spoolDir = Files.createTempDirectory("gm-attach-spool-test").toFile();
        try {
            AtomicBoolean readCalled = new AtomicBoolean(false);
            InputStream neverRead = new InputStream() {
                @Override
                public int read() {
                    readCalled.set(true);
                    return 0;
                }
            };
            try {
                WebActivity.readBoundedBytes(neverRead, 101, 100, spoolDir);
                fail("expected AttachmentTooLargeException");
            } catch (WebActivity.AttachmentTooLargeException expected) {
                assertEquals(false, readCalled.get());
            }

            byte[] payload = new byte[150_000];
            for (int i = 0; i < payload.length; i++) payload[i] = (byte) (i * 31);
            // Known exact size reads directly without temp files.
            assertArrayEquals(payload, WebActivity.readBoundedBytes(
                    new ByteArrayInputStream(payload), payload.length, 200_000, spoolDir));
            // Unknown size (-1) and declared 0 with non-empty body spool via temp file and clean up.
            assertArrayEquals(payload, WebActivity.readBoundedBytes(
                    new ByteArrayInputStream(payload), -1L, 200_000, spoolDir));
            assertArrayEquals(payload, WebActivity.readBoundedBytes(
                    new ByteArrayInputStream(payload), 0L, 200_000, spoolDir));
            // Empty stream with declared 0 returns empty array cleanly.
            assertArrayEquals(new byte[0], WebActivity.readBoundedBytes(
                    new ByteArrayInputStream(new byte[0]), 0L, 200_000, spoolDir));
            // Stream larger than smaller declared size spools cleanly within cap.
            assertArrayEquals(payload, WebActivity.readBoundedBytes(
                    new ByteArrayInputStream(payload), 100L, 200_000, spoolDir));

            try {
                WebActivity.readBoundedBytes(new ByteArrayInputStream(payload), -1L, 100_000, spoolDir);
                fail("expected AttachmentTooLargeException for oversized unknown stream");
            } catch (WebActivity.AttachmentTooLargeException expected) {
                // Expected.
            }
            try {
                WebActivity.readBoundedBytes(new ByteArrayInputStream(new byte[101]), 100L, 100, spoolDir);
                fail("expected AttachmentTooLargeException when stream exceeds knownSize == maxBytes");
            } catch (WebActivity.AttachmentTooLargeException expected) {
                // Expected.
            }

            String[] leftovers = spoolDir.list();
            assertEquals("spool temp files must always be cleaned up", 0, leftovers == null ? 0 : leftovers.length);
        } finally {
            spoolDir.delete();
        }
    }
}
