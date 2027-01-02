package rocks.spotifast.tv

import android.app.Application
import rocks.spotifast.tv.ui.Covers

class App : Application() {
    override fun onCreate() {
        super.onCreate()
        Prefs.open(this)
        Covers.open(this)
        Rules.start()
        PlaybackService.watch(this)
    }
}
