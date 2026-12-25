#!/bin/sh
# Builds SeaDive-Helper.apk with tools every Ubuntu and Debian has; no Android Studio, no downloads.
#   sudo apt-get install openjdk-21-jdk-headless aapt dalvik-exchange apksigner zipalign libandroid-23-java android-framework-res
#   sh android/build.sh [keystore.p12]      (without one, a throw-away test key is made)
set -eu
cd "$(dirname "$0")"
out=build; rm -rf $out; mkdir -p $out/gen $out/classes
jar=/usr/lib/android-sdk/platforms/android-23/android.jar
res=/usr/share/android-framework-res/framework-res.apk
aapt package -f -m -J $out/gen -S res -M AndroidManifest.xml -I $res -F $out/app.apk --min-sdk-version 24 --target-sdk-version 34 -0 arsc
javac -nowarn -source 8 -target 8 -bootclasspath $jar -d $out/classes $(find src $out/gen -name '*.java') 2>&1 | grep -v "^warning\|^Note\|^[0-9]* warning" || true
dalvik-exchange --dex --min-sdk-version=24 --output=$out/classes.dex $out/classes
(cd $out && aapt add -f app.apk classes.dex > /dev/null)
zipalign -f 4 $out/app.apk $out/aligned.apk
key=${1:-$out/test.p12}
if [ ! -f "$key" ]; then
  keytool -genkeypair -keystore "$key" -storetype PKCS12 -storepass seadive-test -alias key -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=SeaDive test" 2> /dev/null
fi
apksigner sign --ks "$key" --ks-pass "${KEY_PASS:-pass:seadive-test}" --out SeaDive-Helper.apk $out/aligned.apk
apksigner verify --min-sdk-version 24 SeaDive-Helper.apk && ls -l SeaDive-Helper.apk
