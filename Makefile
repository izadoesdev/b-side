APP = target/B-Side.app
DEST = $(HOME)/Applications/B-Side.app

.PHONY: bundle install
bundle: target/B-Side.icns
	cargo build --locked --release
	mkdir -p "$(APP)/Contents/MacOS" "$(APP)/Contents/Resources"
	cp Info.plist "$(APP)/Contents/"
	cp target/B-Side.icns "$(APP)/Contents/Resources/"
	cp fonts/OFL.txt "$(APP)/Contents/Resources/DM-Sans-OFL.txt"
	xcrun strip -x -o "$(APP)/Contents/MacOS/B-Side" target/release/b-side
	codesign --force --sign - "$(APP)"
	codesign --verify --strict "$(APP)"

target/B-Side.icns: cassette.png icon.pl
	mkdir -p target
	perl icon.pl $< $@

install: bundle
	ditto "$(APP)" "$(DEST)"
	codesign --verify --strict "$(DEST)"
