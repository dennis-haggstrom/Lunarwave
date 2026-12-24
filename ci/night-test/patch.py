# TEMPORARY (removed before release): test hooks for night mode on an emulator.
import re,sys
exo=sys.argv[1]=='exo'
f='app/android/app/src/main/kotlin/app/palantiri/palantiri/MainActivity.kt'
s=open(f).read()
s=s.replace('                "cacheDir" ->','''                "rms" -> {
                    val v = vis ?: android.media.audiofx.Visualizer(0).also {
                        it.scalingMode = android.media.audiofx.Visualizer.SCALING_MODE_AS_PLAYED
                        it.measurementMode = android.media.audiofx.Visualizer.MEASUREMENT_MODE_PEAK_RMS
                        it.enabled = true
                        vis = it
                    }
                    val m = android.media.audiofx.Visualizer.MeasurementPeakRms()
                    v.getMeasurementPeakRms(m)
                    result.success(m.mRms)
                }
                "cacheDir" ->''',1)
s=s.replace('    private var channel: MethodChannel? = null\n','    private var channel: MethodChannel? = null\n    private var vis: android.media.audiofx.Visualizer? = null\n',1)
if exo:
    s,n=re.subn(r'private val exoTv: Boolean by lazy \{.*?\n    \}\n','private val exoTv: Boolean = true\n',s,count=1,flags=re.S); assert n==1
open(f,'w').write(s)
m='app/android/app/src/main/AndroidManifest.xml'; t=open(m).read()
t=t.replace('<uses-permission android:name="android.permission.INTERNET" />','<uses-permission android:name="android.permission.INTERNET" /><uses-permission android:name="android.permission.RECORD_AUDIO"/><uses-permission android:name="android.permission.MODIFY_AUDIO_SETTINGS"/>',1)
open(m,'w').write(t)
