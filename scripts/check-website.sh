#!/usr/bin/env bash
# Checks the website: every file the page names is there, and opening it loads
# nothing from another site. A link that someone chooses to follow is allowed.
#
# Usage: scripts/check-website.sh [folder], where the folder defaults to website/.
# Exits with 0 if the site passes and 1 if it does not.
set -euo pipefail
site=${1:-"$(cd "$(dirname "$0")/.." && pwd)/website"}
page="$site/index.html"
if [ ! -f "$page" ]; then
  echo "there is no index.html in $site"
  exit 1
fi
exec perl - "$site" "$page" <<'PERL'
use strict;
use warnings;
my ($site, $page) = @ARGV;
open my $in, '<', $page or die "cannot read $page\n";
my $text = do { local $/; <$in> };
my (%problems, @files);

my $OUTSIDE = qr{^(?:[a-z][a-z0-9+.-]*:)?//}i;

# What an element names. Only a link (<a>) may point at another site.
while ($text =~ /<([a-zA-Z][\w-]*)\b([^<>]*)>/g) {
    my ($element, $inside) = (lc $1, $2);
    while ($inside =~ /(?<![\w-])(src|srcset|href|poster|data)\s*=\s*(?:"([^"]*)"|'([^']*)')/gi) {
        my ($name, $value) = (lc $1, $2 // $3);
        for my $url (lc $name eq 'srcset' ? map { (split ' ')[0] // () } split /,/, $value : $value) {
            next if $url =~ /\$\{/ || $url =~ /^(?:#|data:|mailto:)/;
            if ($url =~ $OUTSIDE) {
                $problems{"<$element> loads from another site: $url"} = 1 unless $element eq 'a';
            } else {
                push @files, $url;
            }
        }
    }
}

# What the styles and the script ask for.
while ($text =~ /(?:url\(|\@import\s+|\bfetch\(|\bimport\(|\bfrom\s+|new\s+(?:WebSocket|EventSource|Worker)\()\s*["'`]?((?:[a-z]+:)?\/\/[^\s"'`)]+)/gi) {
    $problems{"the page loads from another site: $1"} = 1;
}

# The sounds are named by two lists in the script.
if ($text =~ /const TRACKS=\[([^\]]*)\]/) {
    my $list = $1;
    push @files, map { 'audio/' . lc($_) . '.mp3' } $list =~ /'([^']+)'/g;
} else {
    $problems{'the list of tracks (const TRACKS) was not found'} = 1;
}
if ($text =~ /const FX=\[(.*?)\]\];/) {
    my $list = "$1]";
    push @files, map { "audio/fx-$_.mp3" } $list =~ /\['([^']+)'/g;
} else {
    $problems{'the list of effects (const FX) was not found'} = 1;
}

for my $file (@files) {
    (my $path = $file) =~ s/[?#].*//s;
    if    ($path =~ m{^/})      { $problems{"this path is not relative: $file"} = 1 }
    elsif (!-f "$site/$path")   { $problems{"a file the page names is missing: $file"} = 1 }
}

print "$_\n" for sort keys %problems;
exit(%problems ? 1 : 0);
PERL
