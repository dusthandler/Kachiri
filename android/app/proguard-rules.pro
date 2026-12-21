# El SDK de Google Cast crea por reflexión el proveedor de opciones que usa Media3.
-keep class androidx.media3.cast.DefaultCastOptionsProvider { *; }
-keep class * implements com.google.android.gms.cast.framework.OptionsProvider { *; }
