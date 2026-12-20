package rs.iced.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.MediaPlayer
import android.media.browse.MediaBrowser
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.service.media.MediaBrowserService
import android.util.Log
import java.io.IOException
import java.util.concurrent.ConcurrentLinkedQueue

/**
 * Owns the playback session, player and notification; mutable state is main-thread only.
 * Release order: session, focus, player, notification, receiver.
 */
class AudioService :
    MediaBrowserService(),
    AudioManager.OnAudioFocusChangeListener {
    companion object {
        const val ACTION_START = "rs.iced.action.START"

        const val ACTION_PAUSE = "rs.iced.action.PAUSE"

        const val ACTION_RESUME = "rs.iced.action.RESUME"

        const val ACTION_STOP = "rs.iced.action.STOP"

        const val ACTION_SEEK = "rs.iced.action.SEEK"

        const val ACTION_METADATA = "rs.iced.action.METADATA"

        const val ACTION_QUERY = "rs.iced.action.QUERY"

        const val EXTRA_FILE = "file"

        const val EXTRA_TITLE = "title"

        const val EXTRA_ARTIST = "artist"

        const val EXTRA_DURATION = "duration"

        const val EXTRA_POSITION = "position"

        const val EVENT_PLAY = 1

        const val EVENT_PAUSE = 2

        const val EVENT_STOP = 3

        const val EVENT_NEXT = 4

        const val EVENT_PREVIOUS = 5

        const val EVENT_SEEK = 6

        private const val TAG = "icedAudioService"

        private const val NOTIFICATION_ID = 7

        private const val CHANNEL_ID = "rs.iced.playback"

        private const val ROOT_ID = "rs.iced.audio"

        private const val CHANNEL_NAME = "iced playback"

        private const val MEDIA_SESSION_TAG = "iced"

        private const val DEFAULT_TITLE = "iced 后台音频"

        private const val ACTION_LABEL_PAUSE = "Pause"

        private const val ACTION_LABEL_RESUME = "Resume"

        private const val ACTION_LABEL_STOP = "Stop"

        // Distinct request codes, or one PendingIntent replaces another.
        private const val REQUEST_CODE_PAUSE = 1

        private const val REQUEST_CODE_RESUME = 2

        private const val REQUEST_CODE_STOP = 3

        private const val ACTION_ICON_PAUSE = android.R.drawable.ic_media_pause

        private const val ACTION_ICON_RESUME = android.R.drawable.ic_media_play

        private const val ACTION_ICON_STOP = android.R.drawable.ic_menu_close_clear_cancel

        // No app resource table; every icon resolves against the framework package.
        private const val ANDROID_RESOURCE_PACKAGE = "android"

        private val PLAYBACK_AUDIO_ATTRIBUTES: AudioAttributes =
            AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build()

        private val PLAYBACK_ACTIONS =
            PlaybackState.ACTION_PLAY or
                PlaybackState.ACTION_PAUSE or
                PlaybackState.ACTION_PLAY_PAUSE or
                PlaybackState.ACTION_STOP or
                PlaybackState.ACTION_SEEK_TO or
                PlaybackState.ACTION_SKIP_TO_NEXT or
                PlaybackState.ACTION_SKIP_TO_PREVIOUS

        // MediaPlayer advances without callbacks, so poll the position twice a second.
        private const val SNAPSHOT_REFRESH_INTERVAL_MS = 500L

        private const val MAX_PENDING_EVENTS = 32

        private val EVENTS = ConcurrentLinkedQueue<Event>()

        // Playing flag and position are copied under one lock, or readers see mismatched pairs.
        private val SNAPSHOT_LOCK = Any()

        private var snapshotPlaying = false

        private var snapshotPositionMs = 0L

        @JvmStatic
        fun hasPendingEvents(): Boolean = !EVENTS.isEmpty()

        @JvmStatic
        fun pollEvent(): Event? = EVENTS.poll()

        @JvmStatic
        fun readSnapshot(): LongArray = synchronized(SNAPSHOT_LOCK) {
            longArrayOf(if (snapshotPlaying) 1L else 0L, snapshotPositionMs)
        }

        @JvmStatic
        private fun publishSnapshot(playing: Boolean, positionMs: Long) {
            synchronized(SNAPSHOT_LOCK) {
                snapshotPlaying = playing
                snapshotPositionMs = positionMs.coerceAtLeast(0L)
            }
        }

        @JvmStatic
        private fun enqueueEvent(type: Int, positionMs: Long) {
            val event = Event()
            event.type = type
            event.positionMs = positionMs
            if (EVENTS.size >= MAX_PENDING_EVENTS) {
                EVENTS.poll()
            }
            EVENTS.add(event)
        }
    }

    // Public fields, no methods: Rust reads them with GetFieldID.
    class Event {
        @JvmField
        var type: Int = 0

        @JvmField
        var positionMs: Long = 0L
    }

    private class SessionCallback(private val service: AudioService) : MediaSession.Callback() {
        override fun onPlay() {
            service.onSessionPlay()
        }

        override fun onPause() {
            service.onSessionPause()
        }

        override fun onStop() {
            service.onSessionStop()
        }

        override fun onSeekTo(positionMs: Long) {
            service.onSessionSeekTo(positionMs)
        }

        override fun onSkipToNext() {
            enqueueEvent(EVENT_NEXT, 0L)
        }

        override fun onSkipToPrevious() {
            enqueueEvent(EVENT_PREVIOUS, 0L)
        }
    }

    private class NoisyReceiver(private val service: AudioService) : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            service.onAudioBecomingNoisy(intent)
        }
    }

    private class SnapshotRefresh(private val service: AudioService) : Runnable {
        override fun run() {
            service.onSnapshotRefresh()
        }
    }

    private var player: MediaPlayer? = null

    private var notificationManager: NotificationManager? = null

    private var audioManager: AudioManager? = null

    private var audioFocusRequest: AudioFocusRequest? = null

    private var session: MediaSession? = null

    private var noisyReceiver: NoisyReceiver? = null

    private var noisyReceiverRegistered = false

    private var mainHandler: Handler? = null

    private var snapshotRefresh: SnapshotRefresh? = null

    private var currentTitle: String? = null

    private var currentArtist: String? = null

    private var currentDurationMs = 0L

    private var resumeAfterFocusGain = false

    override fun onCreate() {
        super.onCreate()
        notificationManager = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
        audioManager = getSystemService(Context.AUDIO_SERVICE) as? AudioManager
        mainHandler = Handler(Looper.getMainLooper())
        snapshotRefresh = SnapshotRefresh(this)
        noisyReceiver = NoisyReceiver(this)
        createPlaybackChannel()
        createMediaSession()
        registerNoisyReceiver()
    }

    // START_NOT_STICKY: playback belongs to the Rust session, so never revive the service alone.
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent == null || intent.action == null) {
            Log.w(TAG, "onStartCommand without an action; stopping the service")
            stopSelf()
            return Service.START_NOT_STICKY
        }
        when (intent.action) {
            ACTION_START -> startPlayback(intent)
            ACTION_PAUSE -> pausePlayback()
            ACTION_RESUME -> resumePlayback()
            ACTION_SEEK -> seekPlayback(intent.getLongExtra(EXTRA_POSITION, 0L))
            ACTION_METADATA -> applyMetadata(intent)
            ACTION_QUERY -> refreshSnapshot()
            ACTION_STOP -> stopSelf()
            else -> Log.w(TAG, "ignoring unknown action ${intent.action}")
        }
        return Service.START_NOT_STICKY
    }

    // Media resumption re-binds this call after a restart; refusing the root disables it.
    override fun onGetRoot(
        clientPackageName: String,
        clientUid: Int,
        rootHints: Bundle?
    ): BrowserRoot? = BrowserRoot(ROOT_ID, null)

    override fun onLoadChildren(
        parentId: String,
        result: MediaBrowserService.Result<List<MediaBrowser.MediaItem>>
    ) {
        result.sendResult(mutableListOf())
    }

    override fun onDestroy() {
        stopSnapshotRefresh()

        publishSnapshot(false, 0L)
        releaseMediaSession()
        abandonAudioFocus()
        releasePlayer()
        stopForeground(Service.STOP_FOREGROUND_REMOVE)
        unregisterNoisyReceiver()
        currentTitle = null
        currentArtist = null
        currentDurationMs = 0L
        resumeAfterFocusGain = false
        super.onDestroy()
    }

    // Permanent loss must not resume on its own; ducking is treated as a full pause.
    override fun onAudioFocusChange(change: Int) {
        when (change) {
            AudioManager.AUDIOFOCUS_LOSS -> {
                resumeAfterFocusGain = false
                if (pauseForInterruption()) {
                    enqueueEvent(EVENT_PAUSE, 0L)
                }
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT,
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> {
                resumeAfterFocusGain = player?.isPlaying == true
                if (pauseForInterruption()) {
                    enqueueEvent(EVENT_PAUSE, 0L)
                }
            }
            AudioManager.AUDIOFOCUS_GAIN -> {
                if (!resumeAfterFocusGain) {
                    return
                }
                resumeAfterFocusGain = false
                enqueueEvent(EVENT_PLAY, 0L)
                resumePlayback()
            }
            else -> Log.w(TAG, "ignoring audio focus change $change")
        }
    }

    private fun onSessionPlay() {
        enqueueEvent(EVENT_PLAY, 0L)
        resumePlayback()
    }

    private fun onSessionPause() {
        enqueueEvent(EVENT_PAUSE, 0L)
        pausePlayback()
    }

    private fun onSessionStop() {
        enqueueEvent(EVENT_STOP, 0L)
        stopSelf()
    }

    private fun onSessionSeekTo(positionMs: Long) {
        enqueueEvent(EVENT_SEEK, positionMs)
        seekPlayback(positionMs)
    }

    private fun onAudioBecomingNoisy(intent: Intent?) {
        val action = intent?.action
        if (action != AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
            Log.w(TAG, "ignoring a broadcast without the expected action: $action")
            return
        }
        if (player?.isPlaying != true) {
            return
        }
        pausePlayback()
        enqueueEvent(EVENT_PAUSE, 0L)
    }

    private fun onSnapshotRefresh() {
        val currentPlayer = player
        if (currentPlayer == null || !currentPlayer.isPlaying) {
            return
        }
        publishSnapshot(true, currentPosition())
        startSnapshotRefresh()
    }

    // A repeated START replaces the track; a failure ends the service, since the caller
    // cannot observe an exception.
    private fun startPlayback(intent: Intent) {
        // start_audio() uses startForegroundService(); satisfy the platform
        // before any early return can stop the service without a notification.
        enterForeground(buildNotification(resolveTitle(intent), false))
        val file = intent.getStringExtra(EXTRA_FILE)
        if (file == null) {
            Log.e(TAG, "START without the required $EXTRA_FILE extra; stopping the service")
            stopSelf()
            return
        }
        val title = resolveTitle(intent)

        releasePlayer()
        val created = MediaPlayer()
        try {
            created.setAudioAttributes(PLAYBACK_AUDIO_ATTRIBUTES)
            created.setDataSource(file)
            created.prepare()
            created.setLooping(true)
            created.start()
        } catch (e: IOException) {
            Log.e(TAG, "cannot play $file; stopping the service", e)
            created.release()
            stopSelf()
            return
        } catch (e: IllegalArgumentException) {
            Log.e(TAG, "cannot play $file; stopping the service", e)
            created.release()
            stopSelf()
            return
        } catch (e: IllegalStateException) {
            Log.e(TAG, "cannot play $file; stopping the service", e)
            created.release()
            stopSelf()
            return
        } catch (e: SecurityException) {
            Log.e(TAG, "cannot play $file; stopping the service", e)
            created.release()
            stopSelf()
            return
        }
        player = created
        currentTitle = title

        currentArtist = null
        currentDurationMs = 0L
        requestAudioFocus()
        publishMetadata()
        publishPlaybackState(PlaybackState.STATE_PLAYING)
        publishSnapshot(true, 0L)
        startSnapshotRefresh()
    }

    private fun pausePlayback() {
        val currentPlayer = player
        if (currentPlayer == null) {
            finishWithoutPlayer(ACTION_PAUSE)
            return
        }
        if (currentPlayer.isPlaying) {
            currentPlayer.pause()
        }
        stopSnapshotRefresh()
        publishSnapshot(false, currentPosition())
        publishPlaybackState(PlaybackState.STATE_PAUSED)
        updateNotification(resolveNotificationTitle(), true)
    }

    private fun resumePlayback() {
        val currentPlayer = player
        if (currentPlayer == null) {
            finishWithoutPlayer(ACTION_RESUME)
            return
        }
        if (!currentPlayer.isPlaying) {
            currentPlayer.start()
        }

        requestAudioFocus()
        publishSnapshot(true, currentPosition())
        publishPlaybackState(PlaybackState.STATE_PLAYING)
        startSnapshotRefresh()
        updateNotification(resolveNotificationTitle(), false)
    }

    // MediaPlayer takes an int; clamp so a large offset cannot wrap negative.
    private fun seekPlayback(positionMs: Long) {
        val currentPlayer = player
        if (currentPlayer == null) {
            finishWithoutPlayer(ACTION_SEEK)
            return
        }

        val target = Math.min(Math.max(positionMs, 0L), Int.MAX_VALUE.toLong()).toInt()
        try {
            currentPlayer.seekTo(target)
        } catch (e: IllegalStateException) {
            Log.w(TAG, "cannot seek to $target ms", e)
            return
        }
        val playing = currentPlayer.isPlaying
        publishSnapshot(playing, target.toLong())
        publishPlaybackState(
            if (playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED
        )
    }

    private fun applyMetadata(intent: Intent) {
        val currentPlayer = player
        if (currentPlayer == null) {
            finishWithoutPlayer(ACTION_METADATA)
            return
        }
        val title = intent.getStringExtra(EXTRA_TITLE)
        if (!title.isNullOrEmpty()) {
            currentTitle = title
        }
        currentArtist = intent.getStringExtra(EXTRA_ARTIST)
        currentDurationMs = Math.max(intent.getLongExtra(EXTRA_DURATION, 0L), 0L)
        publishMetadata()
        updateNotification(resolveNotificationTitle(), !currentPlayer.isPlaying)
    }

    private fun refreshSnapshot() {
        val currentPlayer = player
        if (currentPlayer == null) {
            publishSnapshot(false, 0L)
            publishPlaybackState(PlaybackState.STATE_STOPPED)
            return
        }
        val playing = currentPlayer.isPlaying
        publishSnapshot(playing, currentPosition())
        publishPlaybackState(
            if (playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED
        )
    }

    private fun resolveTitle(intent: Intent): String {
        val title = intent.getStringExtra(EXTRA_TITLE)
        return if (title.isNullOrEmpty()) DEFAULT_TITLE else title
    }

    private fun resolveNotificationTitle(): String {
        val title = currentTitle
        return if (title.isNullOrEmpty()) DEFAULT_TITLE else title
    }

    private fun finishWithoutPlayer(action: String) {
        Log.w(TAG, action + " received with no prepared player; stopping the service")
        stopSelf()
    }

    // IMPORTANCE_LOW keeps a looped track out of the heads-up area; actions stay visible.
    private fun createPlaybackChannel() {
        val manager = notificationManager
        if (manager == null) {
            Log.w(TAG, "notification manager unavailable; playback notification will not show")
            return
        }

        val channel =
            NotificationChannel(
                CHANNEL_ID,
                CHANNEL_NAME,
                NotificationManager.IMPORTANCE_LOW
            )
        manager.createNotificationChannel(channel)
    }

    // Active at creation so headset/Bluetooth keys reach the app before the first START.
    private fun createMediaSession() {
        val created = MediaSession(this, MEDIA_SESSION_TAG)

        created.setCallback(SessionCallback(this))
        created.setPlaybackState(createPlaybackState(PlaybackState.STATE_STOPPED, 0L))
        created.setActive(true)
        session = created

        val launch = packageManager.getLaunchIntentForPackage(packageName)
        if (launch != null) {
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            created.setSessionActivity(
                PendingIntent.getActivity(
                    this,
                    0,
                    launch,
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
                )
            )
        }

        setSessionToken(created.sessionToken)
    }

    // Deactivate before releasing so no transport callback reaches a released session.
    private fun releaseMediaSession() {
        val released = session ?: return
        session = null

        released.setActive(false)
        released.release()
    }

    // Playing carries speed 1.0 so the platform can extrapolate the lock-screen position.
    private fun publishPlaybackState(state: Int) {
        val activeSession = session ?: return
        val position =
            if (state == PlaybackState.STATE_PLAYING || state == PlaybackState.STATE_PAUSED) {
                currentPosition()
            } else {
                0L
            }

        val speed = if (state == PlaybackState.STATE_PLAYING) 1.0f else 0.0f
        activeSession.setPlaybackState(createPlaybackState(state, position, speed))
    }

    private fun createPlaybackState(state: Int, position: Long): PlaybackState =
        createPlaybackState(
            state,
            position,
            if (state == PlaybackState.STATE_PLAYING) 1.0f else 0.0f
        )

    private fun createPlaybackState(state: Int, position: Long, speed: Float): PlaybackState =
        PlaybackState.Builder()
            .setActions(PLAYBACK_ACTIONS)
            .setState(state, position, speed)
            .build()

    private fun publishMetadata() {
        val activeSession = session ?: return
        val builder =
            MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, resolveNotificationTitle())
        val artist = currentArtist
        if (!artist.isNullOrEmpty()) {
            builder.putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
        }
        if (currentDurationMs > 0L) {
            builder.putLong(MediaMetadata.METADATA_KEY_DURATION, currentDurationMs)
        }
        activeSession.setMetadata(builder.build())
    }

    private fun currentPosition(): Long {
        val currentPlayer = player
        if (currentPlayer == null) {
            return 0L
        }
        try {
            return Math.max(currentPlayer.currentPosition.toLong(), 0L)
        } catch (e: IllegalStateException) {
            Log.w(TAG, "cannot read the playback position", e)
            return 0L
        }
    }

    private fun startSnapshotRefresh() {
        val handler = mainHandler
        val refresh = snapshotRefresh
        if (handler == null || refresh == null) {
            return
        }
        handler.removeCallbacks(refresh)
        handler.postDelayed(refresh, SNAPSHOT_REFRESH_INTERVAL_MS)
    }

    private fun stopSnapshotRefresh() {
        val handler = mainHandler
        val refresh = snapshotRefresh
        if (handler == null || refresh == null) {
            return
        }
        handler.removeCallbacks(refresh)
    }

    // A protected broadcast is exempt from the API 33 exported-flag requirement.
    private fun registerNoisyReceiver() {
        val receiver = noisyReceiver
        if (noisyReceiverRegistered || receiver == null) {
            return
        }
        try {
            registerReceiver(
                receiver,
                IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY)
            )
            noisyReceiverRegistered = true
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "cannot register the noisy receiver; unplugging will not pause", e)
        } catch (e: SecurityException) {
            Log.w(TAG, "cannot register the noisy receiver; unplugging will not pause", e)
        }
    }

    private fun unregisterNoisyReceiver() {
        if (!noisyReceiverRegistered) {
            return
        }
        noisyReceiverRegistered = false
        try {
            unregisterReceiver(noisyReceiver)
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "the noisy receiver was already unregistered", e)
        }
    }

    private fun buildNotification(titleText: String, resumable: Boolean): Notification {
        val transport =
            if (resumable) {
                createAction(
                    ACTION_LABEL_RESUME,
                    ACTION_ICON_RESUME,
                    REQUEST_CODE_RESUME,
                    ACTION_RESUME
                )
            } else {
                createAction(
                    ACTION_LABEL_PAUSE,
                    ACTION_ICON_PAUSE,
                    REQUEST_CODE_PAUSE,
                    ACTION_PAUSE
                )
            }
        val stop =
            createAction(ACTION_LABEL_STOP, ACTION_ICON_STOP, REQUEST_CODE_STOP, ACTION_STOP)
        val builder =
            Notification.Builder(this, CHANNEL_ID)
                .setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle(titleText)
                .setOngoing(true)
                .addAction(transport)
                .addAction(stop)
        val activeSession = session
        if (activeSession != null) {
            // MediaStyle needs the session token; without it there are no transport controls.
            builder.setStyle(
                Notification.MediaStyle()
                    .setMediaSession(activeSession.sessionToken)
                    .setShowActionsInCompactView(0, 1)
            )
        }
        return builder.build()
    }

    // FLAG_IMMUTABLE from API 31; UPDATE_CURRENT keeps a rebuilt action on the live service.
    private fun createAction(
        label: String,
        icon: Int,
        requestCode: Int,
        action: String
    ): Notification.Action {
        val intent = Intent(this, AudioService::class.java).setAction(action)
        val pendingIntent =
            PendingIntent.getService(
                this,
                requestCode,
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            )

        val actionIcon = Icon.createWithResource(ANDROID_RESOURCE_PACKAGE, icon)
        return Notification.Action.Builder(actionIcon, label, pendingIntent).build()
    }

    private fun updateNotification(titleText: String, resumable: Boolean) {
        val manager = notificationManager
        if (manager == null) {
            Log.w(TAG, "notification manager unavailable; playback notification left unchanged")
            return
        }
        manager.notify(NOTIFICATION_ID, buildNotification(titleText, resumable))
    }

    private fun enterForeground(notification: Notification) {
        // The service type is only accepted from API 29; below that use the two-argument form.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun releasePlayer() {
        val released = player ?: return
        player = null
        try {
            released.stop()
        } catch (e: IllegalStateException) {
            // stop() rejects a player that never started; release() below frees the decoder.
        }
        released.release()
    }

    // Focus is advisory: the Rust session cannot observe a denial, so playback continues.
    private fun requestAudioFocus() {
        val manager = audioManager
        if (manager == null) {
            Log.w(TAG, "audio manager unavailable; playing without audio focus")
            return
        }
        var request = audioFocusRequest
        if (request == null) {
            val handler = requireNotNull(mainHandler) {
                "the audio service was started without a main handler"
            }
            request =
                AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                    .setAudioAttributes(PLAYBACK_AUDIO_ATTRIBUTES)
                    .setOnAudioFocusChangeListener(this, handler)
                    .build()
            audioFocusRequest = request
        }
        val result = manager.requestAudioFocus(request)
        if (result != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
            Log.w(TAG, "audio focus not granted (result $result); playing anyway")
        }
    }

    private fun abandonAudioFocus() {
        val manager = audioManager
        val request = audioFocusRequest
        if (manager == null || request == null) {
            return
        }

        manager.abandonAudioFocusRequest(request)
        audioFocusRequest = null
    }

    private fun pauseForInterruption(): Boolean {
        if (player?.isPlaying != true) {
            return false
        }
        pausePlayback()
        return true
    }
}
