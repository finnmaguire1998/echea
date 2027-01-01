#!/usr/bin/env bash
# The rules for the text of tickets, pull requests, commits and comments, as
# CONTRIBUTING.md sets them out. The agent hook and the GitHub workflow both run
# this script, so that they cannot disagree.
#
# Usage: scripts/check-text.sh <kind> [options], with the text on standard input.
#   ticket   a ticket's body. A bug if it has the label `bug` or steps to reproduce.
#   pr       a pull request's description
#   commit   a whole commit message
#   comment  a comment
#   keys     a diff, whose added lines are searched for keys and passwords
# Options:
#   --title <text>   the title of a ticket or pull request
#   --label <name>   a label of a ticket. Give it once for each label.
#   --need-size      a ticket must have exactly one size label
#   --merge          the commit is a merge, which needs no sign-off
#
# Exits with 0 if the text passes, 1 if it does not, and 2 if it was run wrongly.
# The report never repeats the words it found, because it may be posted in public.
set -euo pipefail
# Read with `read`, because the older bash on a Mac mishandles quotes in a
# heredoc inside $(...). `read` ends with 1 at the end of the text.
IFS= read -r -d '' program <<'PERL' || true
use strict;
use warnings;
use utf8;

my @TICKET_SECTIONS = ('Summary', 'Why it matters', 'Current behaviour',
    'Expected behaviour', 'Scope', 'Where to look', 'Acceptance criteria', 'How to test');
my @BUG_SECTIONS = ('Summary', 'Why it matters', 'Current behaviour', 'Steps to reproduce',
    'Expected behaviour', 'Acceptance criteria', 'How to test',
    'App version', 'macOS version', 'Mac model');

# Each rule is [what to report, pattern]. Keys are also searched for in diffs.
my @KEYS = (
    ['a key or password', qr/\bgh[pousr]_[A-Za-z0-9]{30,}/],
    ['a key or password', qr/\bgithub_pat_[A-Za-z0-9_]{40,}/],
    ['a key or password', qr/\bsk-[A-Za-z0-9_-]{32,}/],
    ['a key or password', qr/\bAKIA[0-9A-Z]{16}\b/],
    ['a key or password', qr/\bxox[abprs]-[A-Za-z0-9-]{20,}/],
    ['a key or password', qr/-----BEGIN [A-Z ]*PRIVATE KEY-----/],
);
my @BANNED = (
    @KEYS,
    ['a Claude link or session line', qr{\bclaude\.(?:ai|com)\b}i],
    ['a Claude link or session line', qr{\bclaude-session\s*:}i],
    ['another repository of the owner', qr{\bfinnmaguire1998/(?!echea(?![\w-]))[\w-]}i],
    ['the private repository', qr{\bprivate\s+repo(?:sitory)?\b}i],
    ['text that quotes a person', qr{\bFinn\s+(?:said|says|asked|wants|wanted|approved|agreed|decided|typed|told)\b}i],
    ['a private message', qr{\bprivate\s+(?:message|chat|conversation)s?\b}i],
    ['a computer path', qr{(?<![\w.])/(?:Users|home|Volumes|mnt|private/tmp|var/folders)/[^\s)"'`]}],
    ['a computer path', qr{\b[A-Za-z]:\\Users\\}],
    ['a computer path', qr{~/(?:Desktop|Documents|Downloads|Library|Music)\b}],
    ['a device name', qr{\b\p{Lu}\p{L}+['’]s\s+(?:MacBook|iMac|Mac|iPhone|iPad|AirPods)\b}],
    ['a device name', qr{\b[A-Za-z0-9]+(?:-[A-Za-z0-9]+)+\.local\b}],
    ['another product', qr{\b(?:Ableton|Logic Pro|GarageBand|FL Studio|Cubase|Nuendo|Pro Tools|Bitwig|Studio One|openDAW|Serum|Moog|Korg|Roland)\b}i],
    ['another product', qr{\b(?:REAPER|Reaper)\b}],
);
# Only tickets: a change that mends a fault has to be able to say so.
my @TICKET_ONLY = (
    ['a security fault, which must be reported privately (see SECURITY.md)',
        qr{\b(?:security\s+(?:fault|hole|flaw|bug)s?|vulnerabilit(?:y|ies)|CVE-\d{4}-\d+)\b}i],
);

my $kind = shift // '';
my ($title, @labels, $need_size, $merge);
while (@ARGV) {
    my $option = shift;
    if    ($option eq '--title')     { $title = shift // '' }
    elsif ($option eq '--label')     { push @labels, shift // '' }
    elsif ($option eq '--need-size') { $need_size = 1 }
    elsif ($option eq '--merge')     { $merge = 1 }
    else  { usage("unknown option $option") }
}
usage("unknown kind '$kind'") unless $kind =~ /^(?:ticket|pr|commit|comment|keys)$/;

sub usage { print STDERR "check-text.sh: $_[0]\n"; exit 2 }

my $text = do { local $/; <STDIN> } // '';
$text =~ s/\r\n?/\n/g;
my @problems;

sub search {
    my ($rules, $where, $line) = @_;
    for my $rule (@$rules) {
        my ($what, $pattern) = @$rule;
        push @problems, "$where contains $what" if $line =~ $pattern;
    }
}

# An email address is allowed on a sign-off or co-author line of a commit, and
# where it cannot reach anyone.
sub search_addresses {
    my ($where, $line) = @_;
    return if $kind eq 'commit' && $line =~ /^(?:Signed-off-by|Co-Authored-By):/i;
    while ($line =~ /\b([\w.+-]+)\@((?:[A-Za-z0-9-]+\.)+[A-Za-z]{2,})\b/g) {
        my ($name, $domain) = ($1, lc $2);
        next if $domain =~ /^(?:\d+x\.|example\.(?:com|org)$|users\.noreply\.github\.com$)/;
        next if "$name\@$domain" =~ /^(?:noreply\@anthropic\.com|git\@github\.com)$/;
        push @problems, "$where contains an email address";
    }
}

# Text without the notes that GitHub does not show.
sub shown {
    my ($part) = @_;
    $part =~ s/<!--.*?(?:-->|\z)//gs;
    return $part;
}

sub is_empty { shown($_[0]) =~ /^(?:\s|_No response_|TBD|TODO|N\/A|[-*.]|\[ \])*$/i }

if ($kind eq 'keys') {
    my $number = 0;
    for my $line (split /\n/, $text) {
        $number++;
        search(\@KEYS, "line $number of the diff", $line) if $line =~ /^\+/;
    }
} else {
    my $number = 0;
    for my $line (split /\n/, $text) {
        $number++;
        search(\@BANNED, "line $number", $line);
        search(\@TICKET_ONLY, "line $number", $line) if $kind eq 'ticket';
        search_addresses("line $number", $line);
    }
    if (defined $title) {
        search(\@BANNED, 'the title', $title);
        search_addresses('the title', $title);
        push @problems, 'the title is empty' if is_empty($title);
    }
}

if ($kind eq 'ticket') {
    # Sections are headed as GitHub writes a form: `### Name`.
    my (%sections, $name);
    for my $line (split /\n/, $text) {
        if ($line =~ /^#{2,3}[ \t]+(.*?)[ \t]*$/) { $name = lc $1; $sections{$name} = '' }
        elsif (defined $name) { $sections{$name} .= "$line\n" }
    }
    my $is_bug = (grep { $_ eq 'bug' } @labels) || exists $sections{'steps to reproduce'};
    for my $section ($is_bug ? @BUG_SECTIONS : @TICKET_SECTIONS) {
        if    (!exists $sections{ lc $section }) { push @problems, "missing section: $section" }
        elsif (is_empty($sections{ lc $section })) { push @problems, "empty section: $section" }
    }
    my $criteria = $sections{'acceptance criteria'};
    if (defined $criteria && !is_empty($criteria) && shown($criteria) !~ /^\s*[-*] \[[ xX]\] +\S/m) {
        push @problems, 'Acceptance criteria must be a checklist, with lines that start "- [ ]"';
    }
    if ($need_size && (grep { /^size: [SML]$/ } @labels) != 1) {
        push @problems, 'a ticket needs exactly one size label: "size: S", "size: M" or "size: L"';
    }
}

if ($kind eq 'pr' && is_empty($text)) { push @problems, 'the description is empty' }

if ($kind eq 'commit') {
    my ($subject) = split /\n/, $text;
    push @problems, 'the title must say what changed, in more than one word'
        unless defined $subject && $subject =~ /\S\s+\S/;
    push @problems, 'there is no Signed-off-by line: commit with "git commit -s"'
        unless $merge || $text =~ /^Signed-off-by: .*<[^<>\s]+\@[^<>\s]+>\s*$/mi;
}

my %seen;
print "$_\n" for grep { !$seen{$_}++ } @problems;
exit(@problems ? 1 : 0);
PERL
exec perl -CSDA -e "$program" -- "$@"
