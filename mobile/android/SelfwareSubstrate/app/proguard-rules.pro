# Preserve JNI entry points and streaming token callback invoked by Rust libselfware_mobile.so
-keep class design.selfware.substrate.bridge.SelfwareCoreJni {
    native <methods>;
    public <methods>;
}
-keep interface design.selfware.substrate.bridge.TokenStreamCallback {
    public boolean onToken(java.lang.String);
}
-keep class * implements design.selfware.substrate.bridge.TokenStreamCallback {
    public boolean onToken(java.lang.String);
}
