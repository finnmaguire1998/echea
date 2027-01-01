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

# Apart from the address of a link someone may follow, the page holds no address
# of another site anywhere: not in an element, a style or the script.
(my $loaded = $text) =~ s{(<a\b[^<>]*?\shref\s*=\s*)(?:"[^"]*"|'[^']*')}{$1""}gi;
while ($loaded =~ m{((?:\b(?:https?|wss?|ftp):|(?<=["'`(=]))//[\w-][^\s"'`)<>]*)}gi) {
    $problems{"the page loads from another site: $1"} = 1;
}

sub named {
    my ($url) = @_;
    push @files, $url unless $url =~ m{^(?:#|data:|mailto:|//|[a-z][a-z0-9+.-]*:)}i || $url =~ /\$\{/;
}

# What elements name. The script is left out, as its `<` is not always a tag.
(my $markup = $text) =~ s{(<script\b[^>]*>).*?</script>}{$1}gsi;
while ($markup =~ /<[a-zA-Z][\w-]*((?:"[^"]*"|'[^']*'|[^'"<>])*)>/g) {
    my $inside = $1;
    while ($inside =~ /(?<![\w-])(src|srcset|href|poster|data)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))/gi) {
        my ($name, $value) = (lc $1, $2 // $3 // $4);
        named($_) for $name eq 'srcset' ? map { (split ' ')[0] // () } split /,/, $value : $value;
    }
}

# What the styles name.
named($1) while $text =~ /\burl\(\s*["']?([^"')\s]+)/gi;

# The sounds are named by two lists in the script.
my @tracks = $text =~ /const TRACKS=\[([^\]]*)\]/ ? $1 =~ /["']([^"']+)["']/g : ();
my @effects = $text =~ /const FX=\[(.*?)\]\];/ ? "$1]" =~ /\[\s*["']([^"']+)["']/g : ();
$problems{'the list of tracks (const TRACKS) was not found'} = 1 unless @tracks;
$problems{'the list of effects (const FX) was not found'} = 1 unless @effects;
push @files, (map { 'audio/' . lc($_) . '.mp3' } @tracks), (map { "audio/fx-$_.mp3" } @effects);

for my $file (@files) {
    (my $path = $file) =~ s/[?#].*//s;
    if    ($path =~ m{^/})      { $problems{"this path is not relative: $file"} = 1 }
    elsif ($path =~ m{(?:^|/)\.\.(?:/|$)}) { $problems{"this path leads outside the site: $file"} = 1 }
    elsif (!-f "$site/$path")   { $problems{"a file the page names is missing: $file"} = 1 }
}

print "$_\n" for sort keys %problems;
exit(%problems ? 1 : 0);
PERL
