# Settings-profile fixtures

Two profiles that Fuji Cookbook wrote against its Demo Camera, a simulated body whose settings file has an invented layout. `fuji-cookbook-demo-map.json` is a map of C2 followed by ISO set by hand; `fuji-cookbook-demo-survey.json` is a survey of a body the app doesn't write to, followed by ISO set by hand into C3. Both say `"simulated": true` and describe no body: their offsets aren't the X-T50's or any other camera's.

[`tests/test_settings_profile_package.py`](../../tests/test_settings_profile_package.py) uses them to check the [profile exporter](../../evidence/settings_profile_package.py) against the strings the client writes.
