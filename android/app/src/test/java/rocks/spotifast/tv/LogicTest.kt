package rocks.spotifast.tv

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import rocks.spotifast.tv.core.Item
import rocks.spotifast.tv.core.Link
import rocks.spotifast.tv.core.LyricLine
import rocks.spotifast.tv.core.Lyrics
import rocks.spotifast.tv.core.Player
import rocks.spotifast.tv.core.Skips
import rocks.spotifast.tv.core.page
import rocks.spotifast.tv.ui.strongest
import rocks.spotifast.tv.ui.time

class LogicTest {
    private val song = Item(
        "track", "spotify:track:1", "Song", artists = listOf(Link("Band", "spotify:artist:9")), durationMs = 200_000,
    )

    private fun refused(
        item: Item = song, trash: Set<String> = emptySet(), explicit: Boolean = false,
        disliked: Boolean = false, habit: Pair<Int, Int> = 0 to 0,
    ) = refusal(item, trash, explicit, disliked, habit)

    @Test
    fun `a song plays unless a rule refuses it`() {
        assertNull(refused())
        assertNotNull(refused(trash = setOf("spotify:track:1")))
        assertNotNull(refused(trash = setOf("spotify:artist:9")))
        assertNull(refused(song.copy(explicit = true)))
        assertNotNull(refused(song.copy(explicit = true), explicit = true))
    }

    @Test
    fun `a few skips do not condemn a song that is also played`() {
        assertNull(refused(disliked = true, habit = 0 to 2))
        assertNull(refused(disliked = true, habit = 2 to 4))
        assertNotNull(refused(disliked = true, habit = 1 to 3))
        assertNull(refused(disliked = false, habit = 0 to 9))
    }

    @Test
    fun `the position moves while playing and stops at the end`() {
        val playing = Player(song, playing = true, positionMs = 10_000, at = 1_000)
        assertEquals(15_000, playing.positionAt(6_000))
        assertEquals(200_000, playing.positionAt(900_000))
        assertEquals(10_000, playing.copy(playing = false).positionAt(6_000))
        assertEquals(10_000, playing.copy(loading = true).positionAt(6_000))
    }

    @Test
    fun `the sung line is the last one started`() {
        val lyrics = Lyrics(listOf(LyricLine(1_000, "a"), LyricLine(5_000, "b")), true, false, "")
        assertEquals(-1, lyrics.lineAt(999))
        assertEquals(0, lyrics.lineAt(4_999))
        assertEquals(1, lyrics.lineAt(60_000))
        assertEquals(-1, lyrics.copy(synced = false).lineAt(60_000))
    }

    @Test
    fun `a page reads what may be missing as absent`() {
        val page = page(JSONObject("""{"items":[{"kind":"track","uri":"u","title":"t","image":null}],"total":1,"next":null}"""))
        assertNull(page.next)
        assertNull(page.items.single().image)
        assertTrue(page.items.single().playable)
        assertEquals(50, page(JSONObject("""{"next":50}""")).next)
    }

    @Test
    fun `times show hours only when there are any`() {
        assertEquals("0:05", time(5_999))
        assertEquals("1:02:03", time(3_723_000))
    }

    @Test
    fun `a grey cover has no colour and a red one is red`() {
        assertNull(strongest(IntArray(100) { 0xFF808080.toInt() }))
        val red = strongest(IntArray(100) { if (it < 60) 0xFFCC2020.toInt() else 0xFF101010.toInt() })!!
        assertTrue(red[0] < 15 || red[0] > 345)
    }

    @Test
    fun `quick skips go out together and a single one at once`() {
        var clock = 10_000L
        val skips = Skips { clock }
        assertTrue(skips.press())
        for (press in 1..8) {
            clock += 150
            assertEquals(false, skips.press())
        }
        assertEquals(Skips.SETTLE_MS, skips.settlesIn())
        clock += Skips.SETTLE_MS
        assertEquals(0L, skips.settlesIn())
        assertEquals(8, skips.take())
        clock += Skips.CALM_MS
        assertTrue(skips.press())
        assertEquals(0, skips.waiting)
    }
}
