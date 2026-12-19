use strict;
use warnings;
use autodie qw(open close);
use File::Temp qw(tempdir);

my ($source, $output) = @ARGV;
my $dir = tempdir(DIR => 'target', CLEANUP => 1);
my $set = "$dir/Small.iconset";
mkdir $set or die $!;

sub bytes {
    open my $file, '<:raw', shift;
    local $/;
    return scalar <$file>;
}

sub chunk {
    my ($tag, $data) = @_;
    return pack('a4Na*', $tag, 8 + length($data), $data);
}

# Let iconutil produce the legacy small icons. It ignores JPEG 2000 inputs.
for my $n (16, 32, 128) {
    for my $scale ($n == 128 ? (1) : (1, 2)) {
        my $size = $n * $scale;
        my $suffix = $scale == 2 ? '@2x' : '';
        system('sips', '-z', $size, $size, $source, '--out', "$set/icon_${n}x$n$suffix.png") == 0 or die "Resize failed";
    }
}
system('iconutil', '-c', 'icns', $set, '-o', "$dir/Small.icns") == 0 or die "Icon build failed";
my $body = substr(bytes("$dir/Small.icns"), 8);

# Store the large sizes as native, alpha-preserving JPEG 2000 ICNS entries.
for my $entry ([256, 'ic08', 'ic13'], [512, 'ic09', 'ic14'], [1024, 'ic10']) {
    my ($size, @tags) = @$entry;
    my $path = "$dir/$size.jp2";
    system('sips', '-z', $size, $size, '-s', 'format', 'jp2', '-s', 'formatOptions', 58,
        $source, '--out', $path) == 0 or die "Compression failed";
    my $image = bytes($path);
    $body .= chunk($_, $image) for @tags;
}
open my $out, '>:raw', "$dir/App.icns";
print $out chunk('icns', $body) or die $!;
close $out;
system('iconutil', '-c', 'iconset', "$dir/App.icns") == 0 or die "Invalid icon";
my @images = glob("$dir/App.iconset/*.png");
die "Missing icon sizes" unless @images == 10;
rename "$dir/App.icns", $output or die $!;
