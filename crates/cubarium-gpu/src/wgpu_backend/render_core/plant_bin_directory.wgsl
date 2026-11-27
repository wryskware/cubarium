// A tagged resident directory stores two independent addresses for each
// brick. An untagged directory is the original compact prefix-sum view.
fn binDirectoryIndex(brick: u32) -> u32 {
    let tag = 2u * P.bricks;
    var i = brick;
    if (arrayLength(&bin_offsets) > tag && bin_offsets[tag] == 0x50414745u) {
        i = 2u * brick;
    }
    return i;
}
