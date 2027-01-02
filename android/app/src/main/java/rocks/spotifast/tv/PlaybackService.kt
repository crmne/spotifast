package rocks.spotifast.tv

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import rocks.spotifast.tv.core.AudioOut
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.core.Player
import rocks.spotifast.tv.ui.Covers

/**
 * Keeps music playing outside the app, and gives the system its media
 * session: the remote's playback keys, Alexa and the now-playing card.
 */
class PlaybackService : Service() {
    private lateinit var media: MediaSession
    private lateinit var wake: PowerManager.WakeLock
    private lateinit var wifi: WifiManager.WifiLock
    private lateinit var focus: Focus
    private var shown: String? = null
    private var idle: Job? = null
    private val watcher = { _: Player, now: Player -> show(now) }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        running = true
        media = MediaSession(this, "Spotifast").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() = Core.setPlaying(true)
                override fun onPause() = Core.setPlaying(false)
                override fun onStop() = Core.setPlaying(false)
                override fun onSkipToNext() { Core.next() }
                override fun onSkipToPrevious() { Core.previous() }
                override fun onSeekTo(position: Long) = Core.seek(position.toInt())
                override fun onFastForward() = Core.seekBy(10_000)
                override fun onRewind() = Core.seekBy(-10_000)
            })
            setSessionActivity(openApp())
            isActive = true
        }
        wake = (getSystemService(POWER_SERVICE) as PowerManager)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "spotifast:playback")
        @Suppress("DEPRECATION")
        wifi = (applicationContext.getSystemService(WIFI_SERVICE) as WifiManager)
            .createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "spotifast:playback")
        wifi.setReferenceCounted(false)
        focus = Focus(getSystemService(AUDIO_SERVICE) as AudioManager)
        if (Build.VERSION.SDK_INT >= 26) {
            val channel = NotificationChannel(CHANNEL, "Playback", NotificationManager.IMPORTANCE_LOW)
            (getSystemService(NOTIFICATION_SERVICE) as NotificationManager).createNotificationChannel(channel)
        }
        Core.watchers += watcher
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        try {
            val notification = notification(Core.player)
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
            } else {
                startForeground(1, notification)
            }
        } catch (error: IllegalStateException) {
            // A phone started music while the app was closed; Android may
            // refuse the promotion, and the music plays for as long as it can.
            Log.w("spotifast", "playback stays in the background", error)
        }
        show(Core.player)
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        running = false
        Core.watchers -= watcher
        idle?.cancel()
        media.release()
        focus.abandon()
        release()
        super.onDestroy()
    }

    private fun release() {
        if (wake.isHeld) wake.release()
        if (wifi.isHeld) wifi.release()
    }

    private fun openApp(): PendingIntent = PendingIntent.getActivity(
        this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
    )

    private fun notification(player: Player): Notification {
        val builder = if (Build.VERSION.SDK_INT >= 26) {
            Notification.Builder(this, CHANNEL)
        } else {
            @Suppress("DEPRECATION") Notification.Builder(this)
        }
        return builder
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(player.track?.title ?: getString(R.string.app_name))
            .setContentText(player.track?.subtitle)
            .setContentIntent(openApp())
            .setStyle(Notification.MediaStyle().setMediaSession(media.sessionToken))
            .build()
    }

    private fun show(player: Player) {
        val track = player.track
        val playing = player.playing && track != null
        media.setPlaybackState(
            PlaybackState.Builder()
                .setActions(
                    PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or
                        PlaybackState.ACTION_SKIP_TO_NEXT or PlaybackState.ACTION_SKIP_TO_PREVIOUS or
                        PlaybackState.ACTION_SEEK_TO or PlaybackState.ACTION_FAST_FORWARD or
                        PlaybackState.ACTION_REWIND or PlaybackState.ACTION_STOP,
                )
                .setState(
                    when {
                        track == null -> PlaybackState.STATE_NONE
                        player.loading -> PlaybackState.STATE_BUFFERING
                        playing -> PlaybackState.STATE_PLAYING
                        else -> PlaybackState.STATE_PAUSED
                    },
                    player.position.toLong(),
                    if (playing) 1f else 0f,
                )
                .build(),
        )
        if (track != null && track.uri != shown) {
            shown = track.uri
            describe(player)
            (getSystemService(NOTIFICATION_SERVICE) as NotificationManager).notify(1, notification(player))
        }
        if (playing) {
            idle?.cancel()
            idle = null
            focus.request()
            if (!wake.isHeld) wake.acquire(12 * 60 * 60_000L)
            if (!wifi.isHeld) wifi.acquire()
        } else if (idle == null) {
            release()
            idle = Core.scope.launch {
                delay(IDLE_MS)
                stopSelf()
            }
        }
    }

    private fun describe(player: Player) {
        val track = player.track ?: return
        val metadata = MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_TITLE, track.title)
            .putString(MediaMetadata.METADATA_KEY_ARTIST, track.subtitle)
            .putString(MediaMetadata.METADATA_KEY_ALBUM, track.album?.name)
            .putLong(MediaMetadata.METADATA_KEY_DURATION, track.durationMs.toLong())
        media.setMetadata(metadata.build())
        Core.scope.launch {
            val cover = Covers.load(track.image ?: return@launch, 300) ?: return@launch
            if (shown == track.uri) {
                media.setMetadata(metadata.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, cover).build())
            }
        }
    }

    /** Pauses for calls and other players, and lowers the music under speech. */
    private class Focus(private val manager: AudioManager) : AudioManager.OnAudioFocusChangeListener {
        private var held = false
        private var resume = false
        private val request = if (Build.VERSION.SDK_INT >= 26) {
            AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                        .build(),
                )
                .setOnAudioFocusChangeListener(this)
                .build()
        } else {
            null
        }

        fun request() {
            if (held) return
            @Suppress("DEPRECATION")
            val answer = if (request != null) {
                manager.requestAudioFocus(request)
            } else {
                manager.requestAudioFocus(this, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN)
            }
            held = answer == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        }

        fun abandon() {
            held = false
            if (request != null) {
                manager.abandonAudioFocusRequest(request)
            } else {
                @Suppress("DEPRECATION") manager.abandonAudioFocus(this)
            }
        }

        override fun onAudioFocusChange(change: Int) {
            when (change) {
                AudioManager.AUDIOFOCUS_GAIN -> {
                    AudioOut.setGain(1f)
                    if (resume) Core.setPlaying(true)
                    resume = false
                }
                AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> AudioOut.setGain(0.3f)
                AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                    resume = Core.player.playing
                    Core.setPlaying(false)
                }
                AudioManager.AUDIOFOCUS_LOSS -> {
                    held = false
                    resume = false
                    Core.setPlaying(false)
                }
            }
        }
    }

    companion object {
        private const val CHANNEL = "playback"
        private const val IDLE_MS = 10 * 60_000L
        private var running = false

        /** Starts the service whenever music starts, from here or from a phone. */
        fun watch(context: Context) {
            Core.watchers += { _, now ->
                if (now.playing && !running) {
                    val intent = Intent(context, PlaybackService::class.java)
                    try {
                        context.startService(intent)
                    } catch (error: IllegalStateException) {
                        Log.w("spotifast", "no playback service from the background", error)
                    }
                }
            }
        }
    }
}
